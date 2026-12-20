// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AppKit
import CTVMate
import CoreMedia
import CoreVideo
import Foundation
import Observation
import VideoToolbox

/// Captures 1-frame live hardware-decoded snapshots for visible channels without continuous preloading:
/// 1. Connects to the stream and feeds incoming bytes into a transient `TvmateMediaSessionHandle`.
/// 2. Immediately cancels the network socket the instant the first video keyframe is parsed.
/// 3. Hardware-decodes that single `CMSampleBuffer` via `VTDecompressionSession` -> `NSImage`.
@Observable
@MainActor
public final class ChannelSnapshotService {
    public var isEnabled: Bool = false
    public private(set) var thumbnails: [Int64: NSImage] = [:]

    private var inFlight = Set<Int64>()

    public init() {}

    public func requestSnapshotIfEligible(
        for channel: ChannelRecord,
        isActivelyPlayingAnotherStream: Bool,
        sourceMaxConnections: Int
    ) {
        guard isEnabled else { return }
        if thumbnails[channel.id] != nil || inFlight.contains(channel.id) {
            return
        }
        // Connection-limit protection: never open a second stream connection if the provider only allows 1!
        if isActivelyPlayingAnotherStream && sourceMaxConnections <= 1 {
            return
        }
        guard let url = URL(string: channel.activeUrl),
              let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https"
        else { return }

        let pathLower = url.path.lowercased()
        // Direct TS / FLV streams yield a keyframe in one socket round-trip (~120 ms)
        if pathLower.hasSuffix(".m3u8") || pathLower.hasSuffix(".mp4") {
            return
        }

        inFlight.insert(channel.id)
        let chId = channel.id
        let ua = channel.activeUserAgent
        let ref = channel.activeReferer

        Task.detached(priority: .utility) { [weak self] in
            let image = await Self.captureSingleKeyframe(url: url, userAgent: ua, referer: ref)
            await MainActor.run {
                guard let self else { return }
                self.inFlight.remove(chId)
                if let image {
                    self.thumbnails[chId] = image
                }
            }
        }
    }

    private static func captureSingleKeyframe(
        url: URL,
        userAgent: String?,
        referer: String?
    ) async -> NSImage? {
        final class KeyframeCollector {
            var formatDesc: CMVideoFormatDescription?
            var firstSample: CMSampleBuffer?
        }

        let collector = KeyframeCollector()
        let collectorPtr = Unmanaged.passUnretained(collector).toOpaque()

        let cbs = TvmateMediaCallbacks(
            user_ctx: collectorPtr,
            on_video_format: { ctx, codecId, _, _, _, _, ptrs, sizes, count in
                guard let ctx, let ptrs, let sizes else { return }
                let col = Unmanaged<KeyframeCollector>.fromOpaque(ctx).takeUnretainedValue()
                col.formatDesc = CMSampleBufferBuilder.makeVideoFormatDescription(
                    codecId: codecId,
                    paramSetPtrs: ptrs,
                    paramSetSizes: sizes,
                    paramSetCount: count
                )
            },
            on_video_sample: { ctx, _, dataPtr, dataLen, pts, dts, isKey in
                guard isKey, let ctx, let dataPtr else { return }
                let col = Unmanaged<KeyframeCollector>.fromOpaque(ctx).takeUnretainedValue()
                guard col.firstSample == nil, let fmt = col.formatDesc else { return }
                col.firstSample = CMSampleBufferBuilder.makeVideoSampleBuffer(
                    formatDescription: fmt,
                    dataPtr: dataPtr,
                    dataLen: dataLen,
                    pts90k: pts,
                    dts90k: dts,
                    isKeyframe: true,
                    displayImmediately: true
                )
            },
            on_audio_format: nil,
            on_audio_sample: nil,
            on_fallback_required: nil
        )

        guard let handle = url.absoluteString.withCString({ tvmate_media_session_new($0, 300.0, cbs) }) else {
            return nil
        }
        defer { tvmate_media_session_free(handle) }

        var req = URLRequest(url: url)
        req.timeoutInterval = 4
        req.setValue((userAgent?.isEmpty == false) ? userAgent! : "TVMate/0.3 (macOS)", forHTTPHeaderField: "User-Agent")
        if let referer, !referer.isEmpty {
            req.setValue(referer, forHTTPHeaderField: "Referer")
        }

        do {
            let (bytes, response) = try await URLSession.shared.bytes(for: req)
            if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                return nil
            }

            var chunk = [UInt8]()
            chunk.reserveCapacity(16_384)
            var totalRead = 0
            let maxProbeBytes = 1_536 * 1024 // Hard cap at 1.5 MB

            for try await b in bytes {
                chunk.append(b)
                totalRead += 1
                if chunk.count >= 16_384 {
                    chunk.withUnsafeBufferPointer { buf in
                        if let base = buf.baseAddress {
                            _ = tvmate_media_session_push(handle, base, buf.count)
                        }
                    }
                    chunk.removeAll(keepingCapacity: true)
                    if collector.firstSample != nil || totalRead >= maxProbeBytes {
                        break // Disconnect immediately on first keyframe!
                    }
                }
            }

            if collector.firstSample == nil && !chunk.isEmpty {
                chunk.withUnsafeBufferPointer { buf in
                    if let base = buf.baseAddress {
                        _ = tvmate_media_session_push(handle, base, buf.count)
                        _ = tvmate_media_session_flush(handle)
                    }
                }
            }
        } catch {
            return nil
        }

        guard let fmt = collector.formatDesc, let sample = collector.firstSample else {
            return nil
        }
        return decodeSingleSampleToImage(formatDescription: fmt, sampleBuffer: sample)
    }

    private static func decodeSingleSampleToImage(
        formatDescription: CMVideoFormatDescription,
        sampleBuffer: CMSampleBuffer
    ) -> NSImage? {
        var sessionOut: VTDecompressionSession?
        let status = VTDecompressionSessionCreate(
            allocator: kCFAllocatorDefault,
            formatDescription: formatDescription,
            decoderSpecification: nil,
            imageBufferAttributes: nil,
            outputCallback: nil,
            decompressionSessionOut: &sessionOut
        )
        guard status == noErr, let session = sessionOut else { return nil }
        defer { VTDecompressionSessionInvalidate(session) }

        var decodedImage: CGImage?
        var flagsOut = VTDecodeInfoFlags()
        VTDecompressionSessionDecodeFrame(
            session,
            sampleBuffer: sampleBuffer,
            flags: [],
            infoFlagsOut: &flagsOut
        ) { decStatus, _, imageBuffer, _, _ in
            guard decStatus == noErr, let pb = imageBuffer else { return }
            var cgImg: CGImage?
            if VTCreateCGImageFromCVPixelBuffer(pb, options: nil, imageOut: &cgImg) == noErr {
                decodedImage = cgImg
            }
        }
        VTDecompressionSessionWaitForAsynchronousFrames(session)

        guard let cg = decodedImage else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: 160, height: 90))
    }
}
