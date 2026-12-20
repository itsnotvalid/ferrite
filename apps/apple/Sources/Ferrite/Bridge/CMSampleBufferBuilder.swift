// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AudioToolbox
import CFerrite
import CoreMedia
import Foundation

/// Zero-overhead builder turning C-ABI slices from `ferrite-media` directly into
/// Apple `CMVideoFormatDescription`, `CMAudioFormatDescription`, and `CMSampleBuffer` objects
/// across H.264, HEVC, AAC-LC, Dolby AC-3, Dolby E-AC-3, MP2, and MP3.
public enum CMSampleBufferBuilder {
    public static func makeVideoFormatDescription(
        codecId: UInt32,
        paramSetPtrs: UnsafePointer<UnsafePointer<UInt8>?>,
        paramSetSizes: UnsafePointer<Int>,
        paramSetCount: Int
    ) -> CMVideoFormatDescription? {
        guard paramSetCount >= 2 else { return nil }
        var pointers: [UnsafePointer<UInt8>] = []
        var sizes: [Int] = []
        pointers.reserveCapacity(paramSetCount)
        sizes.reserveCapacity(paramSetCount)

        for i in 0..<paramSetCount {
            guard let p = paramSetPtrs[i] else { return nil }
            pointers.append(p)
            sizes.append(paramSetSizes[i])
        }

        var formatDesc: CMFormatDescription?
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
                        extensions: nil,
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
        case FERRITE_AUDIO_CODEC_MP2:
            return "MPEG Layer II"
        case FERRITE_AUDIO_CODEC_MP3:
            return "MP3"
        case FERRITE_AUDIO_CODEC_AC3:
            return "Dolby AC-3"
        case FERRITE_AUDIO_CODEC_EAC3:
            return "Dolby E-AC-3"
        default:
            return "Audio"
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
        let framesPerPacket: UInt32
        switch Int32(codecId) {
        case FERRITE_AUDIO_CODEC_AAC_LC:
            formatID = kAudioFormatMPEG4AAC
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1024
        case FERRITE_AUDIO_CODEC_MP2:
            formatID = kAudioFormatMPEGLayer2
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1152
        case FERRITE_AUDIO_CODEC_MP3:
            formatID = kAudioFormatMPEGLayer3
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1152
        case FERRITE_AUDIO_CODEC_AC3:
            formatID = kAudioFormatAC3
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1536
        case FERRITE_AUDIO_CODEC_EAC3:
            formatID = kAudioFormatEnhancedAC3
            framesPerPacket = samplesPerFrame > 0 ? samplesPerFrame : 1536
        default:
            return nil
        }

        var asbd = AudioStreamBasicDescription(
            mSampleRate: Float64(sampleRate),
            mFormatID: formatID,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: framesPerPacket,
            mBytesPerFrame: 0,
            mChannelsPerFrame: UInt32(channels),
            mBitsPerChannel: 0,
            mReserved: 0
        )

        let rawCookieBytes: [UInt8]
        if let cookiePtr, cookieLen > 0 {
            let slice = Array(UnsafeBufferPointer(start: cookiePtr, count: cookieLen))
            if Int32(codecId) == FERRITE_AUDIO_CODEC_AAC_LC {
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

        var packetDesc = AudioStreamPacketDescription(
            mStartOffset: 0,
            mVariableFramesInPacket: 0,
            mDataByteSize: UInt32(dataLen)
        )
        var sampleBuffer: CMSampleBuffer?
        let _ = sampleCount
        let status = CMAudioSampleBufferCreateReadyWithPacketDescriptions(
            allocator: kCFAllocatorDefault,
            dataBuffer: block,
            formatDescription: formatDescription,
            sampleCount: 1,
            presentationTimeStamp: CMTime(value: pts90k, timescale: 90_000),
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

    private static func buildMPEG4AudioESDSCookie(asc: [UInt8]) -> [UInt8] {
        let ascLen = UInt8(clamping: asc.count)
        var cookie: [UInt8] = []
        cookie.reserveCapacity(25 + asc.count)

        cookie.append(0x03)
        cookie.append(23 + ascLen)
        cookie.append(contentsOf: [0x00, 0x00])
        cookie.append(0x00)

        cookie.append(0x04)
        cookie.append(15 + ascLen)
        cookie.append(0x40)
        cookie.append(0x15)
        cookie.append(contentsOf: [0x00, 0x00, 0x00])
        cookie.append(contentsOf: [0x00, 0x00, 0x00, 0x00])
        cookie.append(contentsOf: [0x00, 0x00, 0x00, 0x00])

        cookie.append(0x05)
        cookie.append(ascLen)
        cookie.append(contentsOf: asc)

        cookie.append(0x06)
        cookie.append(0x01)
        cookie.append(0x02)

        return cookie
    }
}
