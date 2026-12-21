// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import AVFoundation
import AVKit
import QuartzCore
import SwiftUI

#if os(macOS)
import AppKit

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

#elseif os(iOS) || os(tvOS)
import UIKit

/// Hosts `AVSampleBufferDisplayLayer` directly in a `UIView` on iOS, iPadOS, and tvOS.
public struct RustSampleBufferLayerView: UIViewRepresentable {
    public let displayLayer: AVSampleBufferDisplayLayer

    public init(displayLayer: AVSampleBufferDisplayLayer) {
        self.displayLayer = displayLayer
    }

    public func makeUIView(context: Context) -> SampleBufferHostUIView {
        SampleBufferHostUIView(sublayer: displayLayer)
    }

    public func updateUIView(_ uiView: SampleBufferHostUIView, context: Context) {
        uiView.attachIfNeeded(displayLayer)
    }
}

/// Hosts `CAMetalLayer` directly in a `UIView` for 1080i GPU motion-adaptive deinterlacing on iOS, iPadOS, and tvOS.
public struct MetalVideoLayerView: UIViewRepresentable {
    public let metalLayer: CAMetalLayer

    public init(metalLayer: CAMetalLayer) {
        self.metalLayer = metalLayer
    }

    public func makeUIView(context: Context) -> SampleBufferHostUIView {
        SampleBufferHostUIView(sublayer: metalLayer)
    }

    public func updateUIView(_ uiView: SampleBufferHostUIView, context: Context) {
        uiView.attachIfNeeded(metalLayer)
    }
}

public final class SampleBufferHostUIView: UIView {
    private weak var hostedLayer: CALayer?

    public init(sublayer: CALayer) {
        super.init(frame: .zero)
        backgroundColor = .black
        isUserInteractionEnabled = false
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
        layer.addSublayer(newLayer)
        hostedLayer = newLayer
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        hostedLayer?.frame = bounds
        CATransaction.commit()
    }
}

/// Hosts native `AVPlayerViewController` with built-in controls hidden for Ferrite's unified OSD.
public struct AVPlayerContainerView: UIViewControllerRepresentable {
    public let player: AVPlayer

    public init(player: AVPlayer) {
        self.player = player
    }

    public func makeUIViewController(context: Context) -> AVPlayerViewController {
        let controller = AVPlayerViewController()
        controller.showsPlaybackControls = false
        controller.videoGravity = .resizeAspect
        #if os(iOS)
        controller.allowsPictureInPicturePlayback = true
        #endif
        controller.player = player
        return controller
    }

    public func updateUIViewController(_ uiViewController: AVPlayerViewController, context: Context) {
        if uiViewController.player !== player {
            uiViewController.player = player
        }
    }
}
#endif

// MARK: - Native Apple AirPlay 2 Route Picker & Live Subtitle Caption Overlay

#if os(macOS)
public struct AirPlayRoutePickerButton: NSViewRepresentable {
    public init() {}

    public func makeNSView(context: Context) -> AVRoutePickerView {
        let picker = AVRoutePickerView()
        picker.isRoutePickerButtonBordered = false
        return picker
    }

    public func updateNSView(_ nsView: AVRoutePickerView, context: Context) {}
}
#elseif os(iOS) || os(tvOS)
public struct AirPlayRoutePickerButton: UIViewRepresentable {
    public init() {}

    public func makeUIView(context: Context) -> AVRoutePickerView {
        let picker = AVRoutePickerView()
        picker.tintColor = .white
        picker.activeTintColor = .systemCyan
        return picker
    }

    public func updateUIView(_ uiView: AVRoutePickerView, context: Context) {}
}
#endif

public struct SubtitleOverlayView: View {
    public let text: String
    public let scale: Float
    public let bgOpacity: Float

    public init(text: String, scale: Float = 1.0, bgOpacity: Float = 0.68) {
        self.text = text
        self.scale = scale
        self.bgOpacity = bgOpacity
    }

    public var body: some View {
        if !text.isEmpty {
            Text(text)
                .font(.system(size: CGFloat(max(13, min(42, 19.0 * scale))), weight: .semibold))
                .foregroundStyle(.white)
                .multilineTextAlignment(.center)
                .shadow(color: .black.opacity(0.85), radius: 2, x: 0, y: 1)
                .padding(.horizontal, 14)
                .padding(.vertical, 7)
                .background(
                    Color.black.opacity(Double(max(0.0, min(1.0, bgOpacity)))),
                    in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                )
                .padding(.horizontal, 28)
                .allowsHitTesting(false)
        }
    }
}
