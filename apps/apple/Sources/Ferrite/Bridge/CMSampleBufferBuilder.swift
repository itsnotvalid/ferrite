// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AudioToolbox
import CFerrite
import CoreMedia
import Foundation
import VideoToolbox

/// Zero-overhead builder turning C-ABI slices from `ferrite-media` directly into
/// Apple `CMVideoFormatDescription` (with HDR10 / HLG / Dolby Vision / HDR10+ / HDR Vivid colorimetry & ST 2086 extensions),
/// `CMAudioFormatDescription` (across 12 native CoreAudio codecs including HE-AAC v1/v2, Dolby Atmos E-AC-3 JOC, AC-4, FLAC, Opus, LPCM),
/// and `CMSampleBuffer` objects.
public enum CMSampleBufferBuilder {
    private static let fourCC_AV01 = CMVideoCodecType(0x6176_3031) // 'av01'

    public static func hdrBadge(
        from hdrMeta: UnsafePointer<FerriteVideoHdrMetadata>?,
        bitDepth: UInt8,
        forceSdr: Bool = false
    ) -> String {
        if forceSdr {
            return bitDepth > 8 ? "\(bitDepth)-bit SDR (Tone-Mapped)" : ""
        }
        guard let meta = hdrMeta?.pointee else {
            return bitDepth > 8 ? "\(bitDepth)-bit" : ""
        }
        let nits: UInt32 = meta.max_cll > 0 ? UInt32(meta.max_cll) : meta.max_mastering_nits
        switch Int32(meta.hdr_format) {
        case FERRITE_HDR_FORMAT_DOLBY_VISION:
            if meta.dolby_vision_profile == 5 || meta.dolby_vision_profile == 8 || meta.dolby_vision_profile == 10 {
                return "Dolby Vision P\(meta.dolby_vision_profile)"
            }
            if meta.dolby_vision_profile > 0 {
                return nits > 0 ? "HDR10 · \(nits) nits" : "HDR10"
            }
            return "Dolby Vision"
        case FERRITE_HDR_FORMAT_HDR10_PLUS:
            return nits > 0 ? "HDR10+ · \(nits) nits" : "HDR10+"
        case FERRITE_HDR_FORMAT_HDR10:
            return nits > 0 ? "HDR10 · \(nits) nits" : "HDR10"
        case FERRITE_HDR_FORMAT_HLG:
            return "HLG · BT.2100"
        case FERRITE_HDR_FORMAT_HDR_VIVID:
            return "HDR Vivid"
        case FERRITE_HDR_FORMAT_SL_HDR:
            return "SL-HDR"
        default:
            return bitDepth > 8 ? "\(bitDepth)-bit SDR" : ""
        }
    }

    public static func makeVideoFormatDescription(
        codecId: UInt32,
        width: UInt32 = 0,
        height: UInt32 = 0,
        hdrMeta: UnsafePointer<FerriteVideoHdrMetadata>? = nil,
        forceSdrToneMap: Bool = false,
        paramSetPtrs: UnsafePointer<UnsafePointer<UInt8>?>,
        paramSetSizes: UnsafePointer<Int>,
        paramSetCount: Int
    ) -> CMVideoFormatDescription? {
        let minSets = (Int32(codecId) == FERRITE_VIDEO_CODEC_AV1) ? 1 : 2
        guard paramSetCount >= minSets else { return nil }

        var pointers: [UnsafePointer<UInt8>] = []
        var sizes: [Int] = []
        pointers.reserveCapacity(paramSetCount)
        sizes.reserveCapacity(paramSetCount)

        for i in 0..<paramSetCount {
            guard let p = paramSetPtrs[i] else { return nil }
            pointers.append(p)
            sizes.append(paramSetSizes[i])
        }

        let extensionsDict = buildColorAndHdrExtensions(hdrMeta: hdrMeta, forceSdrToneMap: forceSdrToneMap)

        if Int32(codecId) == FERRITE_VIDEO_CODEC_AV1 {
            guard VTIsHardwareDecodeSupported(fourCC_AV01) else {
                return nil
            }
            guard sizes[0] > 0 else { return nil }
            let seqObu = Array(UnsafeBufferPointer(start: pointers[0], count: sizes[0]))
            var av1C = Data([0x81, 0x0D, 0x0C, 0x00])
            av1C.append(contentsOf: seqObu)

            var av1Ext = extensionsDict
            av1Ext[kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms] = [
                "av1C" as CFString: av1C as CFData
            ] as CFDictionary

            var av1Desc: CMVideoFormatDescription?
            let status = CMVideoFormatDescriptionCreate(
                allocator: kCFAllocatorDefault,
                codecType: fourCC_AV01,
                width: Int32(max(16, width)),
                height: Int32(max(16, height)),
                extensions: av1Ext as CFDictionary,
                formatDescriptionOut: &av1Desc
            )
            return status == noErr ? av1Desc : nil
        }

        var formatDesc: CMFormatDescription?
        let extCF: CFDictionary? = extensionsDict.isEmpty ? nil : (extensionsDict as CFDictionary)
        let status: OSStatus = pointers.withUnsafeBufferPointer { ptrBuf in
            sizes.withUnsafeBufferPointer { sizeBuf in
                guard let pBase = ptrBuf.baseAddress, let sBase = sizeBuf.baseAddress else {
                    return kCMFormatDescriptionError_InvalidParameter
                }
                switch Int32(codecId) {
                case FERRITE_VIDEO_CODEC_H264:
                    return CMVideoFormatDescriptionCreateFromH264ParameterSets(
                        allocator: kCFAllocatorDefault,
                        parameterSetCount: paramSetCount,
                        parameterSetPointers: pBase,
                        parameterSetSizes: sBase,
                        nalUnitHeaderLength: 4,
                        formatDescriptionOut: &formatDesc
                    )
                case FERRITE_VIDEO_CODEC_HEVC:
                    return CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                        allocator: kCFAllocatorDefault,
                        parameterSetCount: paramSetCount,
                        parameterSetPointers: pBase,
                        parameterSetSizes: sBase,
                        nalUnitHeaderLength: 4,
                        extensions: extCF,
                        formatDescriptionOut: &formatDesc
                    )
                default:
                    return kCMFormatDescriptionError_InvalidParameter
                }
            }
        }

        guard status == noErr else { return nil }
        return formatDesc
    }

    private static func buildColorAndHdrExtensions(
        hdrMeta: UnsafePointer<FerriteVideoHdrMetadata>?,
        forceSdrToneMap: Bool
    ) -> [CFString: Any] {
        guard let meta = hdrMeta?.pointee else { return [:] }
        var ext: [CFString: Any] = [:]

        if forceSdrToneMap {
            ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_ITU_R_709_2
            ext[kCMFormatDescriptionExtension_TransferFunction] = kCMFormatDescriptionTransferFunction_ITU_R_709_2
            ext[kCMFormatDescriptionExtension_YCbCrMatrix] = kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2
            return ext
        }

        let isHdr = Int32(meta.hdr_format) != FERRITE_HDR_FORMAT_SDR

        // Color Primaries (CICP 9 = BT.2020, 12 = P3-D65, 1 = BT.709)
        switch meta.color_primaries {
        case 9:
            ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_ITU_R_2020
        case 12:
            ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_P3_D65
        case 1:
            ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_ITU_R_709_2
        default:
            if isHdr {
                ext[kCMFormatDescriptionExtension_ColorPrimaries] = kCMFormatDescriptionColorPrimaries_ITU_R_2020
            }
        }

        // Transfer Function (CICP 16 = SMPTE ST 2084 PQ, 18 = ITU-R BT.2100 HLG, 1 = BT.709)
        if meta.transfer_characteristics == 18 || Int32(meta.hdr_format) == FERRITE_HDR_FORMAT_HLG {
            ext[kCMFormatDescriptionExtension_TransferFunction] = kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG
        } else if meta.transfer_characteristics == 16 || isHdr {
            ext[kCMFormatDescriptionExtension_TransferFunction] = kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ
        } else if meta.transfer_characteristics == 1 {
            ext[kCMFormatDescriptionExtension_TransferFunction] = kCMFormatDescriptionTransferFunction_ITU_R_709_2
        }

        // YCbCr Matrix (CICP 9/10 = BT.2020, 1 = BT.709)
        if meta.matrix_coefficients == 9 || meta.matrix_coefficients == 10 || meta.color_primaries == 9 || isHdr {
            ext[kCMFormatDescriptionExtension_YCbCrMatrix] = kCMFormatDescriptionYCbCrMatrix_ITU_R_2020
        } else if meta.matrix_coefficients == 1 {
            ext[kCMFormatDescriptionExtension_YCbCrMatrix] = kCMFormatDescriptionYCbCrMatrix_ITU_R_709_2
        }

        ext[kCMFormatDescriptionExtension_FullRangeVideo] = meta.full_range as CFBoolean

        // SMPTE ST 2086 Mastering Display Color Volume (24-byte big-endian)
        if meta.has_mdcv {
            let mdcvData = withUnsafeBytes(of: meta.mdcv_24b) { Data($0) }
            ext[kCMFormatDescriptionExtension_MasteringDisplayColorVolume] = mdcvData as CFData
        }

        // CTA-861.3 Content Light Level Info (4-byte big-endian MaxCLL + MaxFALL)
        if meta.has_cll {
            let cllData = withUnsafeBytes(of: meta.cll_4b) { Data($0) }
            ext[kCMFormatDescriptionExtension_ContentLightLevelInfo] = cllData as CFData
        }

        return ext
    }

    public static func makeVideoSampleBuffer(
        formatDescription: CMVideoFormatDescription,
        dataPtr: UnsafePointer<UInt8>,
        dataLen: Int,
        pts90k: Int64,
        dts90k: Int64,
        isKeyframe: Bool,
        displayImmediately: Bool
    ) -> CMSampleBuffer? {
        guard dataLen > 0, let block = makeOwnedBlockBuffer(src: dataPtr, length: dataLen) else {
            return nil
        }

        let pts = CMTime(value: pts90k, timescale: 90_000)
        let dts = dts90k == pts90k ? CMTime.invalid : CMTime(value: dts90k, timescale: 90_000)
        var timing = CMSampleTimingInfo(
            duration: .invalid,
            presentationTimeStamp: pts,
            decodeTimeStamp: dts
        )
        var sampleSize = dataLen
        var sampleBuffer: CMSampleBuffer?

        let status = CMSampleBufferCreateReady(
            allocator: kCFAllocatorDefault,
            dataBuffer: block,
            formatDescription: formatDescription,
            sampleCount: 1,
            sampleTimingEntryCount: 1,
            sampleTimingArray: &timing,
            sampleSizeEntryCount: 1,
            sampleSizeArray: &sampleSize,
            sampleBufferOut: &sampleBuffer
        )
        guard status == noErr, let sample = sampleBuffer else { return nil }

        if let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true)
            as? [NSMutableDictionary],
           let dict = attachments.first
        {
            dict[kCMSampleAttachmentKey_NotSync] = !isKeyframe
            if displayImmediately {
                dict[kCMSampleAttachmentKey_DisplayImmediately] = true
            }
        }

        return sample
    }

    public static func audioCodecDisplayName(_ codecId: UInt32) -> String {
        switch Int32(codecId) {
        case FERRITE_AUDIO_CODEC_AAC_LC:
            return "AAC-LC"
        case FERRITE_AUDIO_CODEC_HE_AAC_V1:
            return "HE-AAC v1"
        case FERRITE_AUDIO_CODEC_HE_AAC_V2:
            return "HE-AAC v2"
        case FERRITE_AUDIO_CODEC_MP2:
            return "MP2"
        case FERRITE_AUDIO_CODEC_MP3:
            return "MP3"
        case FERRITE_AUDIO_CODEC_AC3:
            return "AC-3"
        case FERRITE_AUDIO_CODEC_EAC3:
            return "E-AC-3"
        case FERRITE_AUDIO_CODEC_EAC3_ATMOS:
            return "E-AC-3 (5.1/7.1 Bed)"
        case FERRITE_AUDIO_CODEC_AC4:
            return "AC-4 (Passthrough Only)"
        case FERRITE_AUDIO_CODEC_DTS:
            return "DTS"
        case FERRITE_AUDIO_CODEC_DTS_HD:
            return "DTS-HD MA (Core 7.1)"
        case FERRITE_AUDIO_CODEC_FLAC:
            return "FLAC"
        case FERRITE_AUDIO_CODEC_OPUS:
            return "Opus"
        case FERRITE_AUDIO_CODEC_LPCM:
            return "LPCM"
        case FERRITE_AUDIO_CODEC_TRUEHD:
            return "Dolby TrueHD (Core 7.1)"
        default:
            return "Audio"
        }
    }

    public static func isAppleAudioToolboxSupported(_ codecId: UInt32) -> Bool {
        switch Int32(codecId) {
        case FERRITE_AUDIO_CODEC_AC4,
             FERRITE_AUDIO_CODEC_DTS,
             FERRITE_AUDIO_CODEC_DTS_HD,
             FERRITE_AUDIO_CODEC_TRUEHD:
            return false
        default:
            return true
        }
    }

    public static func makeAudioFormatDescription(
        codecId: UInt32,
        sampleRate: UInt32,
        channels: UInt8,
        samplesPerFrame: UInt32,
        cookiePtr: UnsafePointer<UInt8>?,
        cookieLen: Int
    ) -> CMAudioFormatDescription? {
        guard sampleRate > 0, channels > 0 else { return nil }

        let formatID: AudioFormatID
        var formatFlags: AudioFormatFlags = 0
        var bytesPerPacket: UInt32 = 0
        var framesPerPacket: UInt32 = 0
        var bytesPerFrame: UInt32 = 0
        var bitsPerChannel: UInt32 = 0
        var usesEsdsWrapper = false

        switch Int32(codecId) {
        case FERRITE_AUDIO_CODEC_AAC_LC:
            formatID = kAudioFormatMPEG4AAC
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1024
            usesEsdsWrapper = true
        case FERRITE_AUDIO_CODEC_HE_AAC_V1:
            formatID = kAudioFormatMPEG4AAC_HE
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 2048
            usesEsdsWrapper = true
        case FERRITE_AUDIO_CODEC_HE_AAC_V2:
            formatID = kAudioFormatMPEG4AAC_HE_V2
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 2048
            usesEsdsWrapper = true
        case FERRITE_AUDIO_CODEC_MP2:
            formatID = kAudioFormatMPEGLayer2
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1152
        case FERRITE_AUDIO_CODEC_MP3:
            formatID = kAudioFormatMPEGLayer3
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1152
        case FERRITE_AUDIO_CODEC_AC3:
            formatID = kAudioFormatAC3
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1536
        case FERRITE_AUDIO_CODEC_EAC3, FERRITE_AUDIO_CODEC_EAC3_ATMOS:
            // Software/OS decodes 5.1/7.1 bed channels only; 3D Atmos object rendering is cut.
            formatID = kAudioFormatEnhancedAC3
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1536
        case FERRITE_AUDIO_CODEC_FLAC:
            formatID = kAudioFormatFLAC
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 4096
        case FERRITE_AUDIO_CODEC_OPUS:
            formatID = kAudioFormatOpus
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 960
        case FERRITE_AUDIO_CODEC_LPCM:
            formatID = kAudioFormatLinearPCM
            formatFlags = kLinearPCMFormatFlagIsSignedInteger | kLinearPCMFormatFlagIsPacked
            bitsPerChannel = 16
            framesPerPacket = 1
            bytesPerFrame = 2 * UInt32(channels)
            bytesPerPacket = bytesPerFrame
        default:
            return nil
        }

        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(sampleRate),
            mFormatID: formatID,
            mFormatFlags: formatFlags,
            mBytesPerPacket: bytesPerPacket,
            mFramesPerPacket: framesPerPacket,
            mBytesPerFrame: bytesPerFrame,
            mChannelsPerFrame: UInt32(channels),
            mBitsPerChannel: bitsPerChannel,
            mReserved: 0
        )

        let rawCookieBytes: [UInt8]
        if formatID == kAudioFormatLinearPCM {
            rawCookieBytes = []
        } else if let cookiePtr, cookieLen > 0 {
            let slice = Array(UnsafeBufferPointer(start: cookiePtr, count: cookieLen))
            if usesEsdsWrapper {
                rawCookieBytes = buildMPEG4AudioESDSCookie(asc: slice)
            } else {
                rawCookieBytes = slice
            }
        } else {
            rawCookieBytes = []
        }

        var formatDesc: CMAudioFormatDescription?
        let status: OSStatus
        if rawCookieBytes.isEmpty {
            status = CMAudioFormatDescriptionCreate(
                allocator: kCFAllocatorDefault,
                asbd: &asbd,
                layoutSize: 0,
                layout: nil,
                magicCookieSize: 0,
                magicCookie: nil,
                extensions: nil,
                formatDescriptionOut: &formatDesc
            )
        } else {
            status = rawCookieBytes.withUnsafeBytes { buf in
                CMAudioFormatDescriptionCreate(
                    allocator: kCFAllocatorDefault,
                    asbd: &asbd,
                    layoutSize: 0,
                    layout: nil,
                    magicCookieSize: buf.count,
                    magicCookie: buf.baseAddress,
                    extensions: nil,
                    formatDescriptionOut: &formatDesc
                )
            }
        }

        guard status == noErr else { return nil }
        return formatDesc
    }

    public static func makeAudioSampleBuffer(
        formatDescription: CMAudioFormatDescription,
        dataPtr: UnsafePointer<UInt8>,
        dataLen: Int,
        pts90k: Int64,
        sampleCount: UInt32
    ) -> CMSampleBuffer? {
        guard dataLen > 0, let block = makeOwnedBlockBuffer(src: dataPtr, length: dataLen) else {
            return nil
        }

        let pts = CMTime(value: pts90k, timescale: 90_000)
        var sampleBuffer: CMSampleBuffer?

        if let asbdPtr = CMAudioFormatDescriptionGetStreamBasicDescription(formatDescription),
           asbdPtr.pointee.mFormatID == kAudioFormatLinearPCM
        {
            let bytesPerFrame = max(2, Int(asbdPtr.pointee.mBytesPerFrame))
            let pcmFrames = max(1, dataLen / bytesPerFrame)
            let status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
                allocator: kCFAllocatorDefault,
                dataBuffer: block,
                formatDescription: formatDescription,
                sampleCount: pcmFrames,
                presentationTimeStamp: pts,
                packetDescriptions: nil,
                sampleBufferOut: &sampleBuffer
            )
            return status == noErr ? sampleBuffer : nil
        }

        let varFrames: UInt32
        if let asbdPtr = CMAudioFormatDescriptionGetStreamBasicDescription(formatDescription),
           asbdPtr.pointee.mFramesPerPacket == 0
        {
            varFrames = sampleCount
        } else {
            varFrames = 0
        }

        guard dataLen >= 0, dataLen <= Int(UInt32.max) else { return nil }
        var packetDesc = AudioStreamPacketDescription(
            mStartOffset: 0,
            mVariableFramesInPacket: varFrames,
            mDataByteSize: UInt32(dataLen)
        )
        let status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: kCFAllocatorDefault,
            dataBuffer: block,
            formatDescription: formatDescription,
            sampleCount: 1,
            presentationTimeStamp: pts,
            packetDescriptions: &packetDesc,
            sampleBufferOut: &sampleBuffer
        )

        guard status == noErr else { return nil }
        return sampleBuffer
    }

    private static func makeOwnedBlockBuffer(src: UnsafePointer<UInt8>, length: Int) -> CMBlockBuffer? {
        var blockBuffer: CMBlockBuffer?
        let createStatus = CMBlockBufferCreateWithMemoryBlock(
            allocator: kCFAllocatorDefault,
            memoryBlock: nil,
            blockLength: length,
            blockAllocator: kCFAllocatorDefault,
            customBlockSource: nil,
            offsetToData: 0,
            dataLength: length,
            flags: kCMBlockBufferAssureMemoryNowFlag,
            blockBufferOut: &blockBuffer
        )
        guard createStatus == kCMBlockBufferNoErr, let block = blockBuffer else {
            return nil
        }

        let copyStatus = CMBlockBufferReplaceDataBytes(
            with: src,
            blockBuffer: block,
            offsetIntoDestination: 0,
            dataLength: length
        )
        guard copyStatus == kCMBlockBufferNoErr else {
            return nil
        }
        return block
    }

    internal static func buildMPEG4AudioESDSCookie(asc: [UInt8]) -> [UInt8] {
        let safeAsc = Array(asc.prefix(232))
        let ascLen = UInt8(safeAsc.count)
        var cookie: [UInt8] = []
        cookie.reserveCapacity(25 + safeAsc.count)

        cookie.append(0x03)
        cookie.append(23 &+ ascLen)
        cookie.append(contentsOf: [0x00, 0x00])
        cookie.append(0x00)

        cookie.append(0x04)
        cookie.append(15 &+ ascLen)
        cookie.append(0x40)
        cookie.append(0x15)
        cookie.append(contentsOf: [0x00, 0x00, 0x00])
        cookie.append(contentsOf: [0x00, 0x00, 0x00, 0x00])
        cookie.append(contentsOf: [0x00, 0x00, 0x00, 0x00])

        cookie.append(0x05)
        cookie.append(ascLen)
        cookie.append(contentsOf: safeAsc)

        cookie.append(0x06)
        cookie.append(0x01)
        cookie.append(0x02)

        return cookie
    }
}
