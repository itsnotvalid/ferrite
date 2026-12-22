// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AVFoundation
import CFerrite
import Combine
import CoreMedia
import Foundation
import QuartzCore

public struct AVPlayerTelemetrySnapshot: Sendable {
    public var videoCodec: String = "Apple AVPlayer"
    public var decoderName: String = "AVFoundation HW"
    public var width: UInt32 = 0
    public var height: UInt32 = 0
    public var fps: Double = 0
    public var bitDepth: UInt8 = 8
    public var hdrBadge: String = ""
    public var audioCodec: String = ""
    public var audioChannels: String = ""
    public var audioSampleRateHz: Int = 0
    public var bitrateMbps: Double = 0
    public var bufferedMs: Double = 0
    public var droppedFrames: Int = 0
    public var playbackRate: Float = 1.0
    public var currentPositionSec: Double = 0
    public var durationSec: Double = 0
    public var incomingCodec: String = "—"
    public var playbackFormat: String = "—"
}

public protocol AVPlayerFallbackEngineDelegate: AnyObject {
    func avPlayerDidBecomeReady(startupMs: Double, width: UInt32, height: UInt32)
    func avPlayerDidUpdateBitrate(mbps: Double)
    func avPlayerDidUpdateTelemetry(_ snapshot: AVPlayerTelemetrySnapshot)
    func avPlayerDidDiscoverTracks(
        audio: [AudioTrackItem],
        selectedAudio: Int,
        subtitles: [SubtitleTrackItem],
        selectedSubtitle: Int
    )
    func avPlayerDidDiscoverHlsVariants(_ variants: [HlsVariantOption])
    func avPlayerDidFinishPlaying()
    func avPlayerDidFail(message: String)
}

/// Native `AVPlayer` engine used automatically for FairPlay/encrypted HLS, fMP4 HLS,
/// MP4 VOD, catch-up seeking, AirPlay 2 whole-stream casting, or circuit-breaker fallback.
public final class AVPlayerFallbackEngine {
    public let player = AVPlayer()
    public weak var delegate: AVPlayerFallbackEngineDelegate?

    private var cancellables = Set<AnyCancellable>()
    private var startTimestamp: CFTimeInterval = 0
    private var telemetryTimer: Timer?
    private var cachedSnapshot = AVPlayerTelemetrySnapshot()
    private var cachedAudioOptions: [AVMediaSelectionOption] = []
    private var cachedSubtitleOptions: [AVMediaSelectionOption] = []
    private var desiredPlaybackSpeed: Float = 1.0
    private var desiredMaxHeight: Int = 0
    private var variantFetchTask: Task<Void, Never>?

    public init() {
        player.automaticallyWaitsToMinimizeStalling = true
        player.allowsExternalPlayback = true
        player.audiovisualBackgroundPlaybackPolicy = .pauses
    }

    deinit {
        stop()
    }

    public func setBackgroundPlayAllowed(_ allowed: Bool) {
        player.audiovisualBackgroundPlaybackPolicy = allowed ? .continuesIfPossible : .pauses
    }

    public func currentTimeSeconds() -> Double {
        let t = player.currentTime().seconds
        return (t.isFinite && t >= 0) ? t : 0
    }

    public func durationSeconds() -> Double {
        guard let item = player.currentItem else { return 0 }
        let d = item.duration.seconds
        return (d.isFinite && d > 0) ? d : 0
    }

    public func seek(toSeconds seconds: Double) {
        guard player.currentItem != nil else { return }
        let clamped = max(0.0, seconds)
        let target = CMTime(seconds: clamped, preferredTimescale: 1000)
        player.seek(to: target, toleranceBefore: .zero, toleranceAfter: .zero)
    }

    public func skip(bySeconds delta: Double) {
        let dur = durationSeconds()
        let next = currentTimeSeconds() + delta
        let target = dur > 0 ? min(dur, max(0.0, next)) : max(0.0, next)
        seek(toSeconds: target)
    }

    public func setPlaybackSpeed(_ speed: Float) {
        desiredPlaybackSpeed = max(0.25, min(4.0, speed))
        if player.timeControlStatus == .playing || player.rate > 0 {
            player.rate = desiredPlaybackSpeed
        }
    }

    public func setMaxResolutionHeight(_ maxHeight: Int) {
        desiredMaxHeight = max(0, maxHeight)
        guard let item = player.currentItem else { return }
        applyPreferredMaxResolution(to: item, maxHeight: desiredMaxHeight)
    }

    private func applyPreferredMaxResolution(to item: AVPlayerItem, maxHeight: Int) {
        if maxHeight <= 0 {
            item.preferredMaximumResolution = .zero
        } else {
            let h = CGFloat(maxHeight)
            let w = (h * 16.0 / 9.0).rounded()
            item.preferredMaximumResolution = CGSize(width: w, height: h)
        }
    }

    public func selectAudioTrack(index: Int) {
        guard let item = player.currentItem, cachedAudioOptions.indices.contains(index) else { return }
        let target = cachedAudioOptions[index]
        Task { @MainActor in
            guard let group = try? await item.asset.loadMediaSelectionGroup(for: .audible) else { return }
            item.select(target, in: group)
        }
    }

    public func selectSubtitleTrack(index: Int) {
        guard let item = player.currentItem else { return }
        Task { @MainActor in
            guard let group = try? await item.asset.loadMediaSelectionGroup(for: .legible) else { return }
            if index < 0 {
                item.select(nil, in: group)
            } else if cachedSubtitleOptions.indices.contains(index) {
                item.select(cachedSubtitleOptions[index], in: group)
            } else if let first = group.defaultOption ?? group.options.first {
                item.select(first, in: group)
            }
        }
    }

    public func setSubtitlesEnabled(_ enabled: Bool, preferredLanguage: String? = nil) {
        guard let item = player.currentItem else { return }
        Task { @MainActor in
            guard let group = try? await item.asset.loadMediaSelectionGroup(for: .legible) else { return }
            if !enabled {
                item.select(nil, in: group)
                return
            }
            if let lang = preferredLanguage, !lang.isEmpty {
                let filtered = AVMediaSelectionGroup.mediaSelectionOptions(
                    from: group.options,
                    with: Locale(identifier: lang)
                )
                if let match = filtered.first {
                    item.select(match, in: group)
                    return
                }
            }
            if let first = group.defaultOption ?? group.options.first {
                item.select(first, in: group)
            }
        }
    }

    public func applySubtitleStyle(
        colorHex: String,
        style: String,
        fontFamily: String,
        bold: Bool,
        scale: Float,
        bgOpacity: Float
    ) {
        guard let item = player.currentItem else { return }
        let hex = colorHex.trimmingCharacters(in: CharacterSet(charactersIn: "#"))
        var r: CGFloat = 1, g: CGFloat = 1, b: CGFloat = 1
        if hex.count == 6, let rgb = UInt64(hex, radix: 16) {
            r = CGFloat((rgb >> 16) & 0xFF) / 255.0
            g = CGFloat((rgb >> 8) & 0xFF) / 255.0
            b = CGFloat(rgb & 0xFF) / 255.0
        }

        let fontName: String = {
            switch fontFamily.lowercased() {
            case "serif": return "Georgia"
            case "mono": return "Menlo"
            case "sans": return "HelveticaNeue"
            default: return "HelveticaNeue"
            }
        }()

        let bgAlpha: CGFloat = {
            switch style.lowercased() {
            case "outline", "shadow": return 0.0
            case "cinema": return CGFloat(max(0.75, min(1.0, bgOpacity)))
            default: return CGFloat(max(0.0, min(1.0, bgOpacity)))
            }
        }()

        let edgeStyle: CFString = {
            switch style.lowercased() {
            case "outline": return kCMTextMarkupCharacterEdgeStyle_Uniform
            case "shadow": return kCMTextMarkupCharacterEdgeStyle_DropShadow
            default: return kCMTextMarkupCharacterEdgeStyle_None
            }
        }()

        let effectiveBgAlpha = style.lowercased() == "cinema" ? max(bgAlpha, 0.85) : bgAlpha
        let attrs: [String: Any] = [
            kCMTextMarkupAttribute_ForegroundColorARGB as String: [1.0, r, g, b],
            kCMTextMarkupAttribute_BackgroundColorARGB as String: [effectiveBgAlpha, 0.0, 0.0, 0.0],
            kCMTextMarkupAttribute_RelativeFontSize as String: Int(max(50, min(250, round(scale * 100.0)))),
            kCMTextMarkupAttribute_FontFamilyName as String: fontName,
            kCMTextMarkupAttribute_BoldStyle as String: bold,
            kCMTextMarkupAttribute_CharacterEdgeStyle as String: edgeStyle,
        ]

        if let rule = AVTextStyleRule(textMarkupAttributes: attrs) {
            item.textStyleRules = [rule]
        }
    }

    public func start(
        url: URL,
        userAgent: String?,
        referer: String?,
        subtitlesEnabled: Bool = true,
        preferredSubtitleLanguage: String? = nil,
        subtitleColor: String = "#FFFFFF",
        subtitleStyle: String = "boxed",
        subtitleFontFamily: String = "system",
        subtitleBold: Bool = true,
        subtitleScale: Float = 1.0,
        subtitleBgOpacity: Float = 0.68,
        initialSeekMs: Int64 = 0,
        playbackSpeed: Float = 1.0,
        maxResolutionHeight: Int = 0
    ) {
        stop()
        startTimestamp = CACurrentMediaTime()
        cachedSnapshot = AVPlayerTelemetrySnapshot()
        desiredPlaybackSpeed = max(0.25, min(4.0, playbackSpeed))
        desiredMaxHeight = max(0, maxResolutionHeight)

        var headers: [String: String] = [:]
        headers["User-Agent"] = (userAgent?.isEmpty == false) ? userAgent! : FerritePlatform.defaultUserAgent
        if let referer, !referer.isEmpty {
            headers["Referer"] = referer
        }

        let options: [String: Any] = [
            "AVURLAssetHTTPHeaderFieldsKey": headers
        ]
        let asset = AVURLAsset(url: url, options: options)
        let item = AVPlayerItem(asset: asset)
        item.preferredForwardBufferDuration = 2.0
        item.appliesPerFrameHDRDisplayMetadata = true
        applyPreferredMaxResolution(to: item, maxHeight: desiredMaxHeight)
        discoverM3u8VariantsIfApplicable(url: url, headers: headers)

        item.publisher(for: \.status)
            .receive(on: DispatchQueue.main)
            .sink { [weak self, weak item] status in
                guard let self, let item else { return }
                switch status {
                case .readyToPlay:
                    let elapsedMs = (CACurrentMediaTime() - self.startTimestamp) * 1000.0
                    let size = item.presentationSize
                    let w = size.width.isFinite && size.width > 0 ? UInt32(size.width) : 0
                    let h = size.height.isFinite && size.height > 0 ? UInt32(size.height) : 0
                    self.cachedSnapshot.width = w
                    self.cachedSnapshot.height = h
                    self.applySubtitleStyle(
                        colorHex: subtitleColor,
                        style: subtitleStyle,
                        fontFamily: subtitleFontFamily,
                        bold: subtitleBold,
                        scale: subtitleScale,
                        bgOpacity: subtitleBgOpacity
                    )
                    self.inspectAssetMetadataAndTracks(
                        item: item,
                        subtitlesEnabled: subtitlesEnabled,
                        preferredSubtitleLanguage: preferredSubtitleLanguage
                    )
                    if initialSeekMs > 1000 {
                        let seekTarget = CMTime(value: initialSeekMs, timescale: 1000)
                        self.player.seek(to: seekTarget, toleranceBefore: .zero, toleranceAfter: .zero)
                    }
                    if abs(self.desiredPlaybackSpeed - 1.0) > 0.01 {
                        self.player.rate = self.desiredPlaybackSpeed
                    }
                    self.delegate?.avPlayerDidBecomeReady(startupMs: elapsedMs, width: w, height: h)
                    self.emitLiveTelemetry(for: item)
                case .failed:
                    let msg = item.error?.localizedDescription ?? "AVPlayer failed to open stream"
                    self.delegate?.avPlayerDidFail(message: msg)
                case .unknown:
                    break
                @unknown default:
                    break
                }
            }
            .store(in: &cancellables)

        NotificationCenter.default.publisher(for: .AVPlayerItemNewAccessLogEntry, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self, weak item] _ in
                guard let self, let item else { return }
                if let event = item.accessLog()?.events.last, event.observedBitrate > 0 {
                    self.delegate?.avPlayerDidUpdateBitrate(mbps: event.observedBitrate / 1_000_000.0)
                }
                self.emitLiveTelemetry(for: item)
            }
            .store(in: &cancellables)

        NotificationCenter.default.publisher(for: .AVPlayerItemDidPlayToEndTime, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                self?.delegate?.avPlayerDidFinishPlaying()
            }
            .store(in: &cancellables)

        player.replaceCurrentItem(with: item)
        player.playImmediately(atRate: desiredPlaybackSpeed)

        telemetryTimer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            guard let self, let current = self.player.currentItem else { return }
            self.emitLiveTelemetry(for: current)
        }
    }

    private func inspectAssetMetadataAndTracks(
        item: AVPlayerItem,
        subtitlesEnabled: Bool,
        preferredSubtitleLanguage: String?
    ) {
        let asset = item.asset
        Task { @MainActor [weak self, weak item] in
            guard let self, let item, self.player.currentItem === item else { return }

            if let videoTracks = try? await asset.loadTracks(withMediaType: .video),
               let vTrack = videoTracks.first
            {
                if let nat = try? await vTrack.load(.naturalSize), nat.width > 0, nat.height > 0 {
                    self.cachedSnapshot.width = UInt32(abs(nat.width))
                    self.cachedSnapshot.height = UInt32(abs(nat.height))
                }
                if let fps = try? await vTrack.load(.nominalFrameRate), fps > 0 {
                    self.cachedSnapshot.fps = Double(fps)
                }
                if let estRate = try? await vTrack.load(.estimatedDataRate), estRate > 0, self.cachedSnapshot.bitrateMbps <= 0.01 {
                    self.cachedSnapshot.bitrateMbps = Double(estRate) / 1_000_000.0
                }
                if let descs = try? await vTrack.load(.formatDescriptions), let desc = descs.first {
                    let subType = CMFormatDescriptionGetMediaSubType(desc)
                    self.cachedSnapshot.videoCodec = Self.fourCCVideoName(subType)
                    if let exts = CMFormatDescriptionGetExtensions(desc) as? [String: Any] {
                        if let bits = exts[kCMFormatDescriptionExtension_BitsPerComponent as String] as? Int, bits > 0 {
                            self.cachedSnapshot.bitDepth = UInt8(clamping: bits)
                        }
                        if let trc = exts[kCMFormatDescriptionExtension_TransferFunction as String] as? String {
                            if trc == (kCMFormatDescriptionTransferFunction_SMPTE_ST_2084_PQ as String) {
                                self.cachedSnapshot.hdrBadge = "HDR10 (PQ)"
                                if self.cachedSnapshot.bitDepth < 10 { self.cachedSnapshot.bitDepth = 10 }
                            } else if trc == (kCMFormatDescriptionTransferFunction_ITU_R_2100_HLG as String) {
                                self.cachedSnapshot.hdrBadge = "HLG"
                                if self.cachedSnapshot.bitDepth < 10 { self.cachedSnapshot.bitDepth = 10 }
                            }
                        }
                        if exts["DolbyVisionConfiguration"] != nil || subType == 0x64766831 || subType == 0x64766865 {
                            self.cachedSnapshot.hdrBadge = "Dolby Vision"
                            if self.cachedSnapshot.bitDepth < 10 { self.cachedSnapshot.bitDepth = 10 }
                        }
                    }
                }
            }

            if let audioTracks = try? await asset.loadTracks(withMediaType: .audio),
               let aTrack = audioTracks.first,
               let descs = try? await aTrack.load(.formatDescriptions),
               let desc = descs.first
            {
                let subType = CMFormatDescriptionGetMediaSubType(desc)
                self.cachedSnapshot.audioCodec = Self.fourCCAudioName(subType)
                if let asbd = CMAudioFormatDescriptionGetStreamBasicDescription(desc)?.pointee {
                    self.cachedSnapshot.audioSampleRateHz = Int(asbd.mSampleRate.rounded())
                    self.cachedSnapshot.audioChannels = Self.channelLayoutLabel(Int(asbd.mChannelsPerFrame))
                }
            }

            var audioItems: [AudioTrackItem] = []
            var selectedAudioIdx = 0
            if let audioGroup = try? await asset.loadMediaSelectionGroup(for: .audible) {
                self.cachedAudioOptions = audioGroup.options
                let selectedOpt = item.currentMediaSelection.selectedMediaOption(in: audioGroup)
                for (idx, opt) in audioGroup.options.enumerated() {
                    if opt == selectedOpt { selectedAudioIdx = idx }
                    let lang = opt.locale?.identifier ?? opt.extendedLanguageTag ?? opt.displayName
                    let codecLabel = self.cachedSnapshot.audioCodec.isEmpty ? "Audio" : self.cachedSnapshot.audioCodec
                    audioItems.append(AudioTrackItem(
                        index: idx,
                        pid: UInt16(idx),
                        codecId: 0,
                        codec: codecLabel,
                        language: lang.isEmpty ? nil : lang,
                        isAtmos: false
                    ))
                }
            }

            var subItems: [SubtitleTrackItem] = []
            var selectedSubIdx = -1
            if let legibleGroup = try? await asset.loadMediaSelectionGroup(for: .legible) {
                self.cachedSubtitleOptions = legibleGroup.options
                if !subtitlesEnabled {
                    item.select(nil, in: legibleGroup)
                } else {
                    var chosen: AVMediaSelectionOption?
                    if let lang = preferredSubtitleLanguage, !lang.isEmpty {
                        chosen = AVMediaSelectionGroup.mediaSelectionOptions(
                            from: legibleGroup.options,
                            with: Locale(identifier: lang)
                        ).first
                    }
                    if chosen == nil {
                        chosen = legibleGroup.defaultOption ?? legibleGroup.options.first
                    }
                    if let chosen {
                        item.select(chosen, in: legibleGroup)
                    }
                }
                let selectedOpt = item.currentMediaSelection.selectedMediaOption(in: legibleGroup)
                for (idx, opt) in legibleGroup.options.enumerated() {
                    if opt == selectedOpt { selectedSubIdx = idx }
                    let lang = opt.locale?.identifier ?? opt.extendedLanguageTag ?? ""
                    subItems.append(SubtitleTrackItem(
                        index: idx,
                        pid: UInt16(idx),
                        formatId: 6,
                        format: "CC/WebVTT",
                        language: lang,
                        label: opt.displayName,
                        hearingImpaired: opt.hasMediaCharacteristic(.describesMusicAndSoundForAccessibility),
                        teletextPage: nil
                    ))
                }
            }

            self.delegate?.avPlayerDidDiscoverTracks(
                audio: audioItems,
                selectedAudio: selectedAudioIdx,
                subtitles: subItems,
                selectedSubtitle: subtitlesEnabled ? selectedSubIdx : -1
            )
            self.emitLiveTelemetry(for: item)
        }
    }

    private func emitLiveTelemetry(for item: AVPlayerItem) {
        var snap = cachedSnapshot
        let size = item.presentationSize
        if size.width.isFinite && size.width > 0 && size.height.isFinite && size.height > 0 {
            snap.width = UInt32(size.width)
            snap.height = UInt32(size.height)
        }
        snap.playbackRate = player.rate
        let nowSec = currentTimeSeconds()
        snap.currentPositionSec = nowSec
        snap.durationSec = durationSeconds()

        let vCodec = (snap.videoCodec.isEmpty || snap.videoCodec == "Apple AVPlayer") ? "" : snap.videoCodec
        let aCodec = snap.audioCodec
        if !vCodec.isEmpty && !aCodec.isEmpty {
            snap.incomingCodec = "\(vCodec) + \(aCodec)"
        } else if !vCodec.isEmpty {
            snap.incomingCodec = vCodec
        } else if !aCodec.isEmpty {
            snap.incomingCodec = aCodec
        }

        var fmtParts: [String] = []
        if snap.width > 0 && snap.height > 0 {
            let pix = snap.bitDepth >= 10 ? "P010 10-bit" : "NV12 8-bit"
            let gamut = !snap.hdrBadge.isEmpty ? "BT.2020 \(snap.hdrBadge)" : "BT.709 SDR"
            fmtParts.append("\(pix) \(gamut)")
        }
        if !snap.audioChannels.isEmpty || snap.audioSampleRateHz > 0 {
            var aud = "PCM"
            if !snap.audioChannels.isEmpty { aud += " \(snap.audioChannels)" }
            if snap.audioSampleRateHz > 0 {
                aud += String(format: " %.1fkHz", Double(snap.audioSampleRateHz) / 1000.0)
            }
            fmtParts.append(aud)
        }
        if !fmtParts.isEmpty {
            snap.playbackFormat = fmtParts.joined(separator: " · ")
        }

        // Compute forward buffer in milliseconds from loadedTimeRanges
        var bufferedSec = 0.0
        for value in item.loadedTimeRanges {
            let range = value.timeRangeValue
            let start = range.start.seconds
            let end = start + range.duration.seconds
            if start.isFinite && end.isFinite && end >= nowSec {
                bufferedSec = max(bufferedSec, end - nowSec)
            }
        }
        snap.bufferedMs = bufferedSec * 1000.0

        if let event = item.accessLog()?.events.last {
            let bps = event.observedBitrate > 0 ? event.observedBitrate : event.indicatedBitrate
            if bps > 0 {
                snap.bitrateMbps = bps / 1_000_000.0
            }
            if event.numberOfDroppedVideoFrames > 0 {
                snap.droppedFrames = event.numberOfDroppedVideoFrames
            }
        }
        cachedSnapshot = snap
        delegate?.avPlayerDidUpdateTelemetry(snap)
    }

    private static func fourCCVideoName(_ code: FourCharCode) -> String {
        switch code {
        case kCMVideoCodecType_H264: return "H.264 (AVC)"
        case kCMVideoCodecType_HEVC: return "H.265 (HEVC)"
        case 0x64766831, 0x64766865: return "Dolby Vision (HEVC)"
        case kCMVideoCodecType_MPEG2Video: return "MPEG-2"
        case kCMVideoCodecType_MPEG4Video: return "MPEG-4"
        case 0x61763031: return "AV1"
        case 0x76703039: return "VP9"
        default: return fourCCToString(code)
        }
    }

    private static func fourCCAudioName(_ code: FourCharCode) -> String {
        switch code {
        case kAudioFormatMPEG4AAC, kAudioFormatMPEG4AAC_HE, kAudioFormatMPEG4AAC_HE_V2: return "AAC"
        case kAudioFormatAC3: return "AC-3"
        case kAudioFormatEnhancedAC3: return "E-AC-3 (DD+)"
        case kAudioFormatFLAC: return "FLAC"
        case kAudioFormatAppleLossless: return "ALAC"
        case kAudioFormatMPEGLayer3: return "MP3"
        case kAudioFormatOpus: return "Opus"
        case kAudioFormatLinearPCM: return "PCM"
        default: return fourCCToString(code)
        }
    }

    private static func fourCCToString(_ code: FourCharCode) -> String {
        let bytes: [UInt8] = [
            UInt8((code >> 24) & 0xFF),
            UInt8((code >> 16) & 0xFF),
            UInt8((code >> 8) & 0xFF),
            UInt8(code & 0xFF),
        ]
        let s = String(bytes: bytes, encoding: .ascii)?.trimmingCharacters(in: .whitespaces) ?? ""
        return s.isEmpty ? "Native" : s.uppercased()
    }

    private static func channelLayoutLabel(_ channels: Int) -> String {
        switch channels {
        case 1: return "1.0 Mono"
        case 2: return "2.0 Stereo"
        case 6: return "5.1 Surround"
        case 8: return "7.1 Surround"
        default: return channels > 0 ? "\(channels) ch" : ""
        }
    }

    private func discoverM3u8VariantsIfApplicable(url: URL, headers: [String: String]) {
        variantFetchTask?.cancel()
        let lower = url.absoluteString.lowercased()
        guard lower.contains(".m3u8") || lower.contains("format=m3u8") || lower.contains("output=hls") else {
            return
        }
        variantFetchTask = Task.detached(priority: .utility) { [weak self] in
            var req = URLRequest(url: url)
            req.timeoutInterval = 8
            for (k, v) in headers {
                req.setValue(v, forHTTPHeaderField: k)
            }
            guard let (data, _) = try? await URLSession.shared.data(for: req),
                  let text = String(data: data, encoding: .utf8),
                  text.contains("#EXT-X-STREAM-INF:")
            else { return }
            let ptr = url.absoluteString.withCString { uCStr in
                text.withCString { tCStr in
                    ferrite_hls_parse_variants_json(uCStr, tCStr)
                }
            }
            guard let ptr else { return }
            let raw = String(cString: ptr)
            ferrite_string_free(ptr)
            if let opts = try? JSONDecoder().decode([HlsVariantOption].self, from: Data(raw.utf8)), !opts.isEmpty {
                await MainActor.run { [weak self] in
                    self?.delegate?.avPlayerDidDiscoverHlsVariants(opts)
                }
            }
        }
    }

    public func setPaused(_ paused: Bool) {
        if paused {
            player.pause()
        } else {
            player.playImmediately(atRate: desiredPlaybackSpeed)
        }
    }

    public func setVolume(_ volume: Float) {
        player.volume = max(0.0, min(1.0, volume))
    }

    public func stop() {
        variantFetchTask?.cancel()
        variantFetchTask = nil
        telemetryTimer?.invalidate()
        telemetryTimer = nil
        cancellables.removeAll()
        cachedAudioOptions = []
        cachedSubtitleOptions = []
        player.pause()
        player.replaceCurrentItem(with: nil)
    }
}
