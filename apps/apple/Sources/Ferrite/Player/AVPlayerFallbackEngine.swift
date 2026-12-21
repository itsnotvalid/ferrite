// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AVFoundation
import Combine
import Foundation
import QuartzCore

public protocol AVPlayerFallbackEngineDelegate: AnyObject {
    func avPlayerDidBecomeReady(startupMs: Double, width: UInt32, height: UInt32)
    func avPlayerDidUpdateBitrate(mbps: Double)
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

    public init() {
        player.automaticallyWaitsToMinimizeStalling = true
        player.allowsExternalPlayback = true
        player.audiovisualBackgroundPlaybackPolicy = .continuesIfPossible
    }

    public func setBackgroundPlayAllowed(_ allowed: Bool) {
        player.audiovisualBackgroundPlaybackPolicy = allowed ? .continuesIfPossible : .pauses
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

    public func start(url: URL, userAgent: String?, referer: String?, subtitlesEnabled: Bool = true, preferredSubtitleLanguage: String? = nil) {
        stop()
        startTimestamp = CACurrentMediaTime()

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
                    self.setSubtitlesEnabled(subtitlesEnabled, preferredLanguage: preferredSubtitleLanguage)
                    self.delegate?.avPlayerDidBecomeReady(startupMs: elapsedMs, width: w, height: h)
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
                guard let self, let event = item?.accessLog()?.events.last else { return }
                if event.observedBitrate > 0 {
                    self.delegate?.avPlayerDidUpdateBitrate(mbps: event.observedBitrate / 1_000_000.0)
                }
            }
            .store(in: &cancellables)

        NotificationCenter.default.publisher(for: .AVPlayerItemDidPlayToEndTime, object: item)
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                self?.delegate?.avPlayerDidFinishPlaying()
            }
            .store(in: &cancellables)

        player.replaceCurrentItem(with: item)
        player.play()
    }

    public func setPaused(_ paused: Bool) {
        if paused {
            player.pause()
        } else {
            player.play()
        }
    }

    public func setVolume(_ volume: Float) {
        player.volume = max(0.0, min(1.0, volume))
    }

    public func stop() {
        cancellables.removeAll()
        player.pause()
        player.replaceCurrentItem(with: nil)
    }
}
