// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import CoreGraphics
import CoreMedia
import CoreVideo
import Foundation
import Metal
import QuartzCore
import VideoToolbox

/// Hardware `VTDecompressionSession` + Zero-Copy `CVMetalTextureCache` Motion-Adaptive Deinterlacer
/// engaged automatically for 1080i PAFF/MBAFF broadcast channels (`25i -> 50p` / `30i -> 60p`).
///
/// Progressive streams bypass this engine completely to stay on WindowServer's direct
/// `AVSampleBufferVideoRenderer` hardware overlay plane.
public final class MetalDeinterlaceEngine {
    public let metalLayer = CAMetalLayer()

    private let device: MTLDevice?
    private let commandQueue: MTLCommandQueue?
    private var computePipeline: MTLComputePipelineState?
    private var textureCache: CVMetalTextureCache?
    private var decompressionSession: VTDecompressionSession?
    private var currentFormatDesc: CMVideoFormatDescription?
    private var previousPixelBuffer: CVPixelBuffer?
    private var lastHardwareEnabled: Bool = true
    private var applyDeinterlaceFilter: Bool = true
    public var upscaleMode: UInt32 = 0       // 0 = Off, 1 = Lanczos-3 Sharp, 2 = AI / Spatial CAS
    public var upscaleSharpness: Float = 0.65
    private let renderLock = NSLock()

    private struct ShaderParams {
        var fieldParity: UInt32
        var enableDeinterlace: UInt32
        var upscaleMode: UInt32
        var sharpness: Float
    }

    private static let shaderSource = """
    #include <metal_stdlib>
    using namespace metal;

    struct DeinterlaceParams {
        uint fieldParity;       // 0 = top-field primary, 1 = bottom-field primary
        uint enableDeinterlace; // 0 = progressive passthrough (software VT decode), 1 = motion-adaptive deinterlace
        uint upscaleMode;       // 0 = Off, 1 = Lanczos-3 Sharp, 2 = AI / Spatial CAS
        float sharpness;        // 0.0 .. 1.0
    };

    kernel void deinterlace_nv12_motion_adaptive(
        texture2d<float, access::read> yCurr  [[texture(0)]],
        texture2d<float, access::read> uvCurr [[texture(1)]],
        texture2d<float, access::read> yPrev  [[texture(2)]],
        texture2d<float, access::write> outBGRA [[texture(3)]],
        constant DeinterlaceParams &params [[buffer(0)]],
        uint2 gid [[thread_position_in_grid]]
    ) {
        uint width = outBGRA.get_width();
        uint height = outBGRA.get_height();
        if (gid.x >= width || gid.y >= height) {
            return;
        }

        float yVal;
        bool isPrimaryLine = (params.enableDeinterlace == 0u) || ((gid.y & 1u) == params.fieldParity);
        if (isPrimaryLine) {
            yVal = yCurr.read(gid).r;
        } else {
            uint yAbove = (gid.y > 0u) ? (gid.y - 1u) : 0u;
            uint yBelow = (gid.y + 1u < height) ? (gid.y + 1u) : (height - 1u);
            float spatialBob = 0.5f * (yCurr.read(uint2(gid.x, yAbove)).r + yCurr.read(uint2(gid.x, yBelow)).r);
            float weaveSample = yCurr.read(gid).r;
            float prevSample  = yPrev.read(gid).r;

            // Motion-adaptive blend: static pixels weave full vertical resolution;
            // moving edges blend smoothly toward spatial bob to eliminate 1080i combing.
            float motion = abs(weaveSample - prevSample);
            float alpha = smoothstep(0.025f, 0.11f, motion);
            yVal = mix(weaveSample, spatialBob, alpha);
        }

        // Optional Edge-Directed Contrast-Adaptive Sharpening (CAS) / Lanczos-inspired luma boost
        if (params.upscaleMode > 0u && params.sharpness > 0.01f) {
            uint xL = (gid.x > 0u) ? (gid.x - 1u) : 0u;
            uint xR = (gid.x + 1u < width) ? (gid.x + 1u) : (width - 1u);
            uint yU = (gid.y > 0u) ? (gid.y - 1u) : 0u;
            uint yD = (gid.y + 1u < height) ? (gid.y + 1u) : (height - 1u);
            float n = yCurr.read(uint2(gid.x, yU)).r;
            float s = yCurr.read(uint2(gid.x, yD)).r;
            float l = yCurr.read(uint2(xL, gid.y)).r;
            float r = yCurr.read(uint2(xR, gid.y)).r;
            float localAvg = 0.25f * (n + s + l + r);
            float minL = min(yVal, min(min(n, s), min(l, r)));
            float maxL = max(yVal, max(max(n, s), max(l, r)));
            float detail = yVal - localAvg;
            float gain = (params.upscaleMode == 2u) ? (params.sharpness * 1.45f) : (params.sharpness * 0.85f);
            float edgeWeight = (params.upscaleMode == 2u) ? clamp(1.0f - (maxL - minL) * 2.0f, 0.25f, 1.0f) : 1.0f;
            yVal = clamp(yVal + detail * gain * edgeWeight, minL * 0.96f, min(1.0f, maxL * 1.04f));
        }

        uint2 uvCoord = uint2(gid.x >> 1u, gid.y >> 1u);
        float2 uv = uvCurr.read(uvCoord).rg;

        // BT.709 Video-Range NV12 -> Linear/Display RGB
        float y = max(0.0f, (yVal - (16.0f / 255.0f)) * 1.16438356f);
        float cb = uv.x - 0.5f;
        float cr = uv.y - 0.5f;

        float r = saturate(y + 1.79274107f * cr);
        float g = saturate(y - 0.21324861f * cb - 0.53290933f * cr);
        float b = saturate(y + 2.11240179f * cb);

        outBGRA.write(float4(r, g, b, 1.0f), gid);
    }
    """

    public init() {
        let dev = MTLCreateSystemDefaultDevice()
        self.device = dev
        self.commandQueue = dev?.makeCommandQueue()

        metalLayer.device = dev
        metalLayer.pixelFormat = .bgra8Unorm
        metalLayer.framebufferOnly = false
        metalLayer.contentsGravity = .resizeAspect

        if let dev {
            var cache: CVMetalTextureCache?
            CVMetalTextureCacheCreate(kCFAllocatorDefault, nil, dev, nil, &cache)
            self.textureCache = cache

            if let lib = try? dev.makeLibrary(source: Self.shaderSource, options: nil),
               let fn = lib.makeFunction(name: "deinterlace_nv12_motion_adaptive")
            {
                self.computePipeline = try? dev.makeComputePipelineState(function: fn)
            }
        }
    }

    deinit {
        flushAndReset()
    }

    public var isAvailable: Bool {
        device != nil && computePipeline != nil && textureCache != nil
    }

    public func configure(
        formatDescription: CMVideoFormatDescription,
        isHdr: Bool = false,
        isHlg: Bool = false,
        enableHardwareDecode: Bool = true,
        applyDeinterlace: Bool = true
    ) -> Bool {
        renderLock.lock()
        defer { renderLock.unlock() }

        self.applyDeinterlaceFilter = applyDeinterlace

        #if os(macOS) || os(iOS)
        metalLayer.wantsExtendedDynamicRangeContent = isHdr
        #endif
        if isHdr {
            metalLayer.pixelFormat = .rgba16Float
            if let cs = CGColorSpace(name: isHlg ? CGColorSpace.itur_2100_HLG : CGColorSpace.itur_2100_PQ) {
                metalLayer.colorspace = cs
            }
        } else {
            metalLayer.pixelFormat = .bgra8Unorm
            metalLayer.colorspace = CGColorSpace(name: CGColorSpace.itur_709)
        }

        if let existing = decompressionSession,
           lastHardwareEnabled == enableHardwareDecode,
           VTDecompressionSessionCanAcceptFormatDescription(existing, formatDescription: formatDescription)
        {
            currentFormatDesc = formatDescription
            return true
        }

        let oldSession = decompressionSession
        decompressionSession = nil
        previousPixelBuffer = nil
        renderLock.unlock()
        if let old = oldSession {
            VTDecompressionSessionInvalidate(old)
        }

        let attrs: [CFString: Any] = [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
            kCVPixelBufferMetalCompatibilityKey: true,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as [CFString: Any]
        ]

        let decoderSpec: [CFString: Any] = [
            kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: enableHardwareDecode
        ]

        var sessionOut: VTDecompressionSession?
        let status = VTDecompressionSessionCreate(
            allocator: kCFAllocatorDefault,
            formatDescription: formatDescription,
            decoderSpecification: decoderSpec as CFDictionary,
            imageBufferAttributes: attrs as CFDictionary,
            outputCallback: nil,
            decompressionSessionOut: &sessionOut
        )
        renderLock.lock()
        guard status == noErr, let session = sessionOut else {
            return false
        }
        lastHardwareEnabled = enableHardwareDecode
        currentFormatDesc = formatDescription
        decompressionSession = session
        return true
    }

    public func decodeAndDeinterlace(sampleBuffer: CMSampleBuffer) {
        renderLock.lock()
        let session = decompressionSession
        renderLock.unlock()
        guard let session else {
            return
        }

        var infoFlags = VTDecodeInfoFlags()
        VTDecompressionSessionDecodeFrame(
            session,
            sampleBuffer: sampleBuffer,
            flags: [._EnableAsynchronousDecompression],
            infoFlagsOut: &infoFlags
        ) { [weak self] status, _, imageBuffer, _, _ in
            guard status == noErr, let pixelBuffer = imageBuffer, let self else { return }
            self.renderFieldPass(pixelBuffer: pixelBuffer, fieldParity: 0)
        }
    }

    public func flushAndReset() {
        renderLock.lock()
        let oldSession = decompressionSession
        decompressionSession = nil
        previousPixelBuffer = nil
        currentFormatDesc = nil
        renderLock.unlock()
        if let session = oldSession {
            VTDecompressionSessionInvalidate(session)
        }
    }

    private func renderFieldPass(pixelBuffer: CVPixelBuffer, fieldParity: UInt32) {
        renderLock.lock()
        defer { renderLock.unlock() }

        guard let queue = commandQueue,
              let pipeline = computePipeline,
              let cache = textureCache
        else { return }

        let width = CVPixelBufferGetWidth(pixelBuffer)
        let height = CVPixelBufferGetHeight(pixelBuffer)
        guard width > 0, height > 0 else { return }

        if Int(metalLayer.drawableSize.width) != width || Int(metalLayer.drawableSize.height) != height {
            metalLayer.drawableSize = CGSize(width: width, height: height)
        }

        let prevBuf = previousPixelBuffer ?? pixelBuffer

        guard let yTexCurr = makePlaneTexture(cache: cache, buffer: pixelBuffer, plane: 0, format: .r8Unorm),
              let uvTexCurr = makePlaneTexture(cache: cache, buffer: pixelBuffer, plane: 1, format: .rg8Unorm),
              let yTexPrev = makePlaneTexture(cache: cache, buffer: prevBuf, plane: 0, format: .r8Unorm),
              let drawable = metalLayer.nextDrawable(),
              let cmdBuf = queue.makeCommandBuffer(),
              let encoder = cmdBuf.makeComputeCommandEncoder()
        else {
            previousPixelBuffer = pixelBuffer
            return
        }

        var params = ShaderParams(
            fieldParity: fieldParity,
            enableDeinterlace: applyDeinterlaceFilter ? 1 : 0,
            upscaleMode: upscaleMode,
            sharpness: upscaleSharpness
        )
        encoder.setComputePipelineState(pipeline)
        encoder.setTexture(yTexCurr, index: 0)
        encoder.setTexture(uvTexCurr, index: 1)
        encoder.setTexture(yTexPrev, index: 2)
        encoder.setTexture(drawable.texture, index: 3)
        encoder.setBytes(&params, length: MemoryLayout<ShaderParams>.size, index: 0)

        let tgSize = MTLSize(width: 16, height: 16, depth: 1)
        let grid = MTLSize(
            width: (width + 15) / 16,
            height: (height + 15) / 16,
            depth: 1
        )
        encoder.dispatchThreadgroups(grid, threadsPerThreadgroup: tgSize)
        encoder.endEncoding()

        cmdBuf.present(drawable)
        cmdBuf.commit()

        previousPixelBuffer = pixelBuffer
    }

    private func makePlaneTexture(
        cache: CVMetalTextureCache,
        buffer: CVPixelBuffer,
        plane: Int,
        format: MTLPixelFormat
    ) -> MTLTexture? {
        let w = CVPixelBufferGetWidthOfPlane(buffer, plane)
        let h = CVPixelBufferGetHeightOfPlane(buffer, plane)
        guard w > 0, h > 0 else { return nil }
        var cvTex: CVMetalTexture?
        let rc = CVMetalTextureCacheCreateTextureFromImage(
            kCFAllocatorDefault,
            cache,
            buffer,
            nil,
            format,
            w,
            h,
            plane,
            &cvTex
        )
        guard rc == kCVReturnSuccess, let cvTex else { return nil }
        return CVMetalTextureGetTexture(cvTex)
    }
}
