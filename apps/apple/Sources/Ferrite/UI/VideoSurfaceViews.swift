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
        autoresizingMask = [.width, .height]
        layer?.backgroundColor = NSColor.black.cgColor
        attachIfNeeded(sublayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public func attachIfNeeded(_ newLayer: CALayer) {
        if let displayLayer = newLayer as? AVSampleBufferDisplayLayer {
            displayLayer.videoGravity = .resizeAspect
        }
        if hostedLayer !== newLayer {
            hostedLayer?.removeFromSuperlayer()
            newLayer.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
            layer?.addSublayer(newLayer)
            hostedLayer = newLayer
        }
        syncHostedLayerFrame()
    }

    public override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        syncHostedLayerFrame()
    }

    public override func layout() {
        super.layout()
        syncHostedLayerFrame()
    }

    private func syncHostedLayerFrame() {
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
        view.autoresizingMask = [.width, .height]
        view.player = player
        return view
    }

    public func updateNSView(_ nsView: AVPlayerView, context: Context) {
        if nsView.player !== player {
            nsView.player = player
        }
        nsView.videoGravity = .resizeAspect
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
        autoresizingMask = [.flexibleWidth, .flexibleHeight]
        isUserInteractionEnabled = false
        attachIfNeeded(sublayer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public func attachIfNeeded(_ newLayer: CALayer) {
        if let displayLayer = newLayer as? AVSampleBufferDisplayLayer {
            displayLayer.videoGravity = .resizeAspect
        }
        if hostedLayer !== newLayer {
            hostedLayer?.removeFromSuperlayer()
            layer.addSublayer(newLayer)
            hostedLayer = newLayer
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        hostedLayer?.frame = bounds
        CATransaction.commit()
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
        uiViewController.videoGravity = .resizeAspect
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
    public let colorHex: String
    public let style: String
    public let fontFamily: String
    public let bold: Bool

    public init(
        text: String,
        scale: Float = 1.0,
        bgOpacity: Float = 0.68,
        colorHex: String = "#FFFFFF",
        style: String = "boxed",
        fontFamily: String = "system",
        bold: Bool = true
    ) {
        self.text = text
        self.scale = scale
        self.bgOpacity = bgOpacity
        self.colorHex = colorHex
        self.style = style
        self.fontFamily = fontFamily
        self.bold = bold
    }

    private var fontDesign: Font.Design {
        switch fontFamily.lowercased() {
        case "serif": return .serif
        case "mono": return .monospaced
        case "sans": return .rounded
        default: return .default
        }
    }

    private var textColor: Color {
        let hex = colorHex.trimmingCharacters(in: CharacterSet(charactersIn: "#"))
        guard hex.count == 6, let rgb = UInt64(hex, radix: 16) else { return .white }
        let r = Double((rgb >> 16) & 0xFF) / 255.0
        let g = Double((rgb >> 8) & 0xFF) / 255.0
        let b = Double(rgb & 0xFF) / 255.0
        return Color(red: r, green: g, blue: b)
    }

    private var resolvedBackgroundOpacity: Double {
        switch style.lowercased() {
        case "outline", "shadow":
            return 0.0
        case "cinema":
            return max(0.75, Double(max(0.0, min(1.0, bgOpacity))))
        default:
            return Double(max(0.0, min(1.0, bgOpacity)))
        }
    }

    public var body: some View {
        if !text.isEmpty {
            let fontSize = CGFloat(max(13, min(46, 19.5 * scale)))
            let baseText = Text(text)
                .font(.system(size: fontSize, weight: bold ? .bold : .medium, design: fontDesign))
                .foregroundStyle(textColor)
                .multilineTextAlignment(.center)

            Group {
                switch style.lowercased() {
                case "outline":
                    baseText
                        .shadow(color: .black, radius: 1, x: -1.5, y: -1.5)
                        .shadow(color: .black, radius: 1, x: 1.5, y: -1.5)
                        .shadow(color: .black, radius: 1, x: -1.5, y: 1.5)
                        .shadow(color: .black, radius: 1, x: 1.5, y: 1.5)
                case "shadow":
                    baseText
                        .shadow(color: .black.opacity(0.95), radius: 3, x: 2, y: 2)
                case "cinema":
                    baseText
                        .shadow(color: .black.opacity(0.8), radius: 1, x: 0, y: 1)
                        .padding(.horizontal, 20)
                        .padding(.vertical, 9)
                        .background(Color.black.opacity(resolvedBackgroundOpacity), in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                default:
                    baseText
                        .shadow(color: .black.opacity(0.85), radius: 2, x: 0, y: 1)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 7)
                        .background(
                            Color.black.opacity(resolvedBackgroundOpacity),
                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                        )
                }
            }
            .padding(.horizontal, 28)
            .allowsHitTesting(false)
        }
    }
}
