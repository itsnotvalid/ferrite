// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AVFoundation
import AVKit
import AppKit
import QuartzCore
import SwiftUI

/// Hosts `AVSampleBufferDisplayLayer` directly in a layer-backed `NSView` for progressive streams.
public struct RustSampleBufferLayerView: NSViewRepresentable {
    public let displayLayer: AVSampleBufferDisplayLayer

    public init(displayLayer: AVSampleBufferDisplayLayer) {
        self.displayLayer = displayLayer
    }

    public func makeNSView(context: Context) -> SampleBufferHostNSView {
        SampleBufferHostNSView(sublayer: displayLayer)
    }

    public func updateNSView(_ nsView: SampleBufferHostNSView, context: Context) {
        nsView.attachIfNeeded(displayLayer)
    }
}

/// Hosts `CAMetalLayer` directly in a layer-backed `NSView` when 1080i GPU motion-adaptive deinterlacing is active.
public struct MetalVideoLayerView: NSViewRepresentable {
    public let metalLayer: CAMetalLayer

    public init(metalLayer: CAMetalLayer) {
        self.metalLayer = metalLayer
    }

    public func makeNSView(context: Context) -> SampleBufferHostNSView {
        SampleBufferHostNSView(sublayer: metalLayer)
    }

    public func updateNSView(_ nsView: SampleBufferHostNSView, context: Context) {
        nsView.attachIfNeeded(metalLayer)
    }
}

public final class SampleBufferHostNSView: NSView {
    private weak var hostedLayer: CALayer?

    public init(sublayer: CALayer) {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.backgroundColor = NSColor.black.cgColor
        attachIfNeeded(sublayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public func attachIfNeeded(_ newLayer: CALayer) {
        guard hostedLayer !== newLayer else { return }
        hostedLayer?.removeFromSuperlayer()
        newLayer.frame = bounds
        newLayer.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        layer?.addSublayer(newLayer)
        hostedLayer = newLayer
    }

    public override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        hostedLayer?.frame = bounds
        CATransaction.commit()
    }
}

/// Hosts native `AVPlayerView` with custom chrome disabled for unified SwiftUI OSD.
public struct AVPlayerContainerView: NSViewRepresentable {
    public let player: AVPlayer

    public init(player: AVPlayer) {
        self.player = player
    }

    public func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.controlsStyle = .none
        view.allowsPictureInPicturePlayback = true
        view.videoGravity = .resizeAspect
        view.player = player
        return view
    }

    public func updateNSView(_ nsView: AVPlayerView, context: Context) {
        if nsView.player !== player {
            nsView.player = player
        }
    }
}
