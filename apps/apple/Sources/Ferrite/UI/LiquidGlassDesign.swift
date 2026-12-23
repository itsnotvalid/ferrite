// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI
#if os(macOS)
import AppKit
#endif

// MARK: - Apple Liquid Glass Design System (macOS 26, iOS 26, iPadOS 26, tvOS 26 + graceful 14–18 fallback)
//
// Follows Apple Developer Documentation ("Adopting Liquid Glass" & "Applying Liquid Glass to custom views"):
// - Uses native `.glassEffect(.regular / .clear, in: shape)` on macOS 26+ / iOS 26+ / iPadOS 26+ / tvOS 26+
//   (`Glass.clear` for media-overlay player chrome; `Glass.regular` for navigation bars, sidebars, and cards)
// - Combines adjacent controls inside `GlassEffectContainer(spacing:)` (`LiquidGlassGroup`) so glass shapes
//   share a unified refraction pass and morph cleanly via `.glassEffectID(_:in:)`
// - Applies native `.buttonStyle(.glass)` / `.buttonStyle(.glassProminent)` on OS 26+
// - Falls back cleanly to `.ultraThinMaterial` + concentric specular rim on macOS 14–15 / iOS 17–18 / tvOS 17–18.

public enum LiquidGlassVariant: Sendable {
    /// Standard Liquid Glass for navigation bars, toolbars, cards, and popovers.
    case regular
    /// High-translucency Liquid Glass recommended by Apple HIG for controls floating over video/media.
    case clear
}

/// Wraps adjacent Liquid Glass elements in Apple's native `GlassEffectContainer` on OS 26+
/// so overlapping or neighboring glass controls blend, refract together, and morph smoothly.
public struct LiquidGlassGroup<Content: View>: View {
    public var spacing: CGFloat
    @ViewBuilder public let content: () -> Content

    public init(spacing: CGFloat = 12, @ViewBuilder content: @escaping () -> Content) {
        self.spacing = spacing
        self.content = content
    }

    public var body: some View {
        #if compiler(>=6.2)
        if #available(macOS 26.0, iOS 26.0, tvOS 26.0, *) {
            GlassEffectContainer(spacing: spacing) {
                content()
            }
        } else {
            content()
        }
        #else
        content()
        #endif
    }
}

public struct LiquidGlassCardModifier: ViewModifier {
    public var cornerRadius: CGFloat
    public var tint: Color?
    public var interactive: Bool
    public var variant: LiquidGlassVariant

    public init(
        cornerRadius: CGFloat = 18,
        tint: Color? = nil,
        interactive: Bool = false,
        variant: LiquidGlassVariant = .regular
    ) {
        self.cornerRadius = cornerRadius
        self.tint = tint
        self.interactive = interactive
        self.variant = variant
    }

    public func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        #if compiler(>=6.2)
        if #available(macOS 26.0, iOS 26.0, tvOS 26.0, *) {
            let base: Glass = (variant == .clear) ? .clear : .regular
            let tinted: Glass = tint.map { base.tint($0) } ?? base
            let configured: Glass = interactive ? tinted.interactive() : tinted
            content.glassEffect(configured, in: shape)
        } else {
            fallbackBody(content: content, shape: shape)
        }
        #else
        fallbackBody(content: content, shape: shape)
        #endif
    }

    @ViewBuilder
    private func fallbackBody(content: Content, shape: RoundedRectangle) -> some View {
        content
            .background {
                ZStack {
                    shape.fill(variant == .clear ? .thinMaterial : .ultraThinMaterial)
                    if let tint {
                        shape.fill(tint.opacity(0.12))
                    }
                    shape.fill(
                        LinearGradient(
                            colors: [
                                Color.white.opacity(0.14),
                                Color.white.opacity(0.03),
                                Color.clear
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    )
                }
            }
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: [
                            Color.white.opacity(0.36),
                            Color.white.opacity(0.10),
                            Color.white.opacity(0.20)
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    ),
                    lineWidth: 0.9
                )
            }
            .shadow(color: Color.black.opacity(0.18), radius: 14, x: 0, y: 6)
    }
}

public struct LiquidGlassCapsuleModifier: ViewModifier {
    public var tint: Color?
    public var interactive: Bool
    public var variant: LiquidGlassVariant

    public init(
        tint: Color? = nil,
        interactive: Bool = true,
        variant: LiquidGlassVariant = .regular
    ) {
        self.tint = tint
        self.interactive = interactive
        self.variant = variant
    }

    public func body(content: Content) -> some View {
        let shape = Capsule(style: .continuous)
        #if compiler(>=6.2)
        if #available(macOS 26.0, iOS 26.0, tvOS 26.0, *) {
            let base: Glass = (variant == .clear) ? .clear : .regular
            let tinted: Glass = tint.map { base.tint($0) } ?? base
            let configured: Glass = interactive ? tinted.interactive() : tinted
            content.glassEffect(configured, in: shape)
        } else {
            fallbackBody(content: content, shape: shape)
        }
        #else
        fallbackBody(content: content, shape: shape)
        #endif
    }

    @ViewBuilder
    private func fallbackBody(content: Content, shape: Capsule) -> some View {
        content
            .background {
                ZStack {
                    shape.fill(variant == .clear ? .thinMaterial : .ultraThinMaterial)
                    if let tint {
                        shape.fill(tint.opacity(0.18))
                    }
                    shape.fill(
                        LinearGradient(
                            colors: [
                                Color.white.opacity(0.18),
                                Color.white.opacity(0.03)
                            ],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                }
            }
            .overlay {
                shape.strokeBorder(
                    LinearGradient(
                        colors: [
                            Color.white.opacity(0.40),
                            Color.white.opacity(0.12)
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    ),
                    lineWidth: 0.85
                )
            }
            .shadow(color: Color.black.opacity(0.16), radius: 10, x: 0, y: 4)
    }
}

public extension View {
    func liquidGlassCard(
        cornerRadius: CGFloat = 18,
        tint: Color? = nil,
        interactive: Bool = false,
        variant: LiquidGlassVariant = .regular
    ) -> some View {
        modifier(
            LiquidGlassCardModifier(
                cornerRadius: cornerRadius,
                tint: tint,
                interactive: interactive,
                variant: variant
            )
        )
    }

    func liquidGlassCapsule(
        tint: Color? = nil,
        interactive: Bool = true,
        variant: LiquidGlassVariant = .regular
    ) -> some View {
        modifier(
            LiquidGlassCapsuleModifier(
                tint: tint,
                interactive: interactive,
                variant: variant
            )
        )
    }

    /// Associates a morphing Liquid Glass identity on OS 26+ (or matchedGeometryEffect on OS 14–18).
    @ViewBuilder
    func liquidGlassMorphID<ID: Hashable & Sendable>(_ id: ID, in namespace: Namespace.ID) -> some View {
        #if compiler(>=6.2)
        if #available(macOS 26.0, iOS 26.0, tvOS 26.0, *) {
            self.glassEffectID(id, in: namespace)
        } else {
            self.matchedGeometryEffect(id: id, in: namespace)
        }
        #else
        self.matchedGeometryEffect(id: id, in: namespace)
        #endif
    }

    /// Applies Apple's native `.buttonStyle(.glass)` / `.buttonStyle(.glassProminent)` on OS 26+,
    /// falling back to bordered / borderedProminent on OS 14–18.
    @ViewBuilder
    func ferriteGlassButton(prominent: Bool = false) -> some View {
        #if compiler(>=6.2)
        if #available(macOS 26.0, iOS 26.0, tvOS 26.0, *) {
            if prominent {
                self.buttonStyle(.glassProminent)
            } else {
                self.buttonStyle(.glass)
            }
        } else {
            if prominent {
                self.buttonStyle(.borderedProminent)
            } else {
                self.buttonStyle(.bordered)
            }
        }
        #else
        if prominent {
            self.buttonStyle(.borderedProminent)
        } else {
            self.buttonStyle(.bordered)
        }
        #endif
    }

    /// Adds native iPadOS/iOS trackpad hover lift/highlight feedback where supported.
    @ViewBuilder
    func ferritePointerHover() -> some View {
        #if os(iOS)
        self.hoverEffect(.highlight)
        #else
        self
        #endif
    }
}

/// Interactive Liquid Glass filter / tab pill following Apple HIG touch & pointer targets.
public struct LiquidGlassChip: View {
    public let title: String
    public var systemImage: String?
    public var badgeCount: Int?
    public let isSelected: Bool
    public var accent: Color = .accentColor
    public let action: () -> Void

    public init(
        title: String,
        systemImage: String? = nil,
        badgeCount: Int? = nil,
        isSelected: Bool,
        accent: Color = .accentColor,
        action: @escaping () -> Void
    ) {
        self.title = title
        self.systemImage = systemImage
        self.badgeCount = badgeCount
        self.isSelected = isSelected
        self.accent = accent
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                if let systemImage {
                    Image(systemName: systemImage)
                        .font(.caption.weight(.semibold))
                }
                Text(title)
                    .font(.caption.weight(isSelected ? .semibold : .medium))
                    .lineLimit(1)
                if let badgeCount, badgeCount > 0 {
                    Text("\(badgeCount)")
                        .font(.system(size: 10, weight: .bold, design: .rounded))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Color.primary.opacity(0.12), in: Capsule())
                }
            }
            .padding(.horizontal, 11)
            .padding(.vertical, 6)
            .foregroundStyle(isSelected ? accent : .primary.opacity(0.85))
            .liquidGlassCapsule(tint: isSelected ? accent : nil, interactive: true)
        }
        .buttonStyle(.plain)
    }
}

/// Wrapping flow layout (`macOS 14+`, `iOS 17+`, `tvOS 17+`) used by DiagnosticsHUDView
/// and filter bars so badges wrap onto compact rows instead of stretching wide.
public struct LiquidGlassFlowLayout: Layout {
    public var horizontalSpacing: CGFloat
    public var verticalSpacing: CGFloat

    public init(horizontalSpacing: CGFloat = 6, verticalSpacing: CGFloat = 6) {
        self.horizontalSpacing = horizontalSpacing
        self.verticalSpacing = verticalSpacing
    }

    public func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        let maxWidth = proposal.width ?? 340
        var currentX: CGFloat = 0
        var currentY: CGFloat = 0
        var rowHeight: CGFloat = 0
        var usedWidth: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > 0 && currentX + size.width > maxWidth {
                currentX = 0
                currentY += rowHeight + verticalSpacing
                rowHeight = 0
            }
            usedWidth = max(usedWidth, currentX + size.width)
            currentX += size.width + horizontalSpacing
            rowHeight = max(rowHeight, size.height)
        }
        return CGSize(width: min(usedWidth, maxWidth), height: currentY + rowHeight)
    }

    public func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        var currentX = bounds.minX
        var currentY = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > bounds.minX && currentX + size.width > bounds.maxX {
                currentX = bounds.minX
                currentY += rowHeight + verticalSpacing
                rowHeight = 0
            }
            subview.place(
                at: CGPoint(x: currentX, y: currentY),
                anchor: .topLeading,
                proposal: ProposedViewSize(size)
            )
            currentX += size.width + horizontalSpacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

#if !os(tvOS)
/// User-draggable Liquid Glass sidebar/column splitter with min/max clamping,
/// macOS resize cursor feedback, and double-click reset.
public struct LiquidGlassVerticalSplitter: View {
    @Binding public var width: CGFloat
    public let minWidth: CGFloat
    public let maxWidth: CGFloat
    public let defaultWidth: CGFloat
    public var onCommit: ((CGFloat) -> Void)?

    @State private var dragStartWidth: CGFloat?
    @State private var isHovering: Bool = false

    public init(
        width: Binding<CGFloat>,
        minWidth: CGFloat,
        maxWidth: CGFloat,
        defaultWidth: CGFloat,
        onCommit: ((CGFloat) -> Void)? = nil
    ) {
        self._width = width
        self.minWidth = minWidth
        self.maxWidth = maxWidth
        self.defaultWidth = defaultWidth
        self.onCommit = onCommit
    }

    public var body: some View {
        ZStack {
            Rectangle()
                .fill(Color.primary.opacity(0.08))
                .frame(width: 1)

            Capsule(style: .continuous)
                .fill(isHovering || dragStartWidth != nil ? Color.accentColor : Color.secondary.opacity(0.35))
                .frame(width: isHovering || dragStartWidth != nil ? 4 : 3, height: 36)
                .animation(.easeOut(duration: 0.15), value: isHovering)
        }
        .frame(width: 8)
        .frame(maxHeight: .infinity)
        .contentShape(Rectangle())
        #if os(macOS)
        .onHover { hovering in
            isHovering = hovering
            if hovering {
                NSCursor.resizeLeftRight.push()
            } else {
                NSCursor.pop()
            }
        }
        #endif
        .onTapGesture(count: 2) {
            withAnimation(.spring(response: 0.25, dampingFraction: 0.82)) {
                width = defaultWidth
            }
            onCommit?(defaultWidth)
        }
        .gesture(
            DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { value in
                    let base = dragStartWidth ?? width
                    if dragStartWidth == nil {
                        dragStartWidth = width
                    }
                    let proposed = min(maxWidth, max(minWidth, base + value.translation.width))
                    width = proposed
                }
                .onEnded { _ in
                    dragStartWidth = nil
                    onCommit?(width)
                }
        )
        .accessibilityLabel("Resize Sidebar")
    }
}
#endif

/// Reusable Liquid Glass settings section card for responsive desktop & tablet preferences.
public struct LiquidGlassSettingsCard<Content: View>: View {
    public let title: String
    public let systemImage: String
    public var subtitle: String?
    @ViewBuilder public let content: () -> Content

    public init(
        title: String,
        systemImage: String,
        subtitle: String? = nil,
        @ViewBuilder content: @escaping () -> Content
    ) {
        self.title = title
        self.systemImage = systemImage
        self.subtitle = subtitle
        self.content = content
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                Image(systemName: systemImage)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(Color.accentColor)
                    .frame(width: 28, height: 28)
                    .background(Color.accentColor.opacity(0.16), in: RoundedRectangle(cornerRadius: 8, style: .continuous))

                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(.headline)
                    if let subtitle, !subtitle.isEmpty {
                        Text(subtitle)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer()
            }

            Divider().opacity(0.3)

            VStack(alignment: .leading, spacing: 12) {
                content()
            }
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .liquidGlassCard(cornerRadius: 20)
    }
}

#if os(macOS)
/// Configures an AppKit `NSWindow` for macOS 26 native Liquid Glass unified toolbar chrome
/// so content extends beneath the translucent glass bar and dragging the glass surface moves the window.
@MainActor
public enum MacWindowChromePolicy {
    public static func configure(_ window: NSWindow, isFullscreen: Bool) {
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isMovableByWindowBackground = !isFullscreen
        if !window.styleMask.contains(.fullSizeContentView) {
            window.styleMask.insert(.fullSizeContentView)
        }
        window.toolbarStyle = .unified
        window.toolbar?.isVisible = !isFullscreen
    }
}

/// Invisible NSView hook that applies `MacWindowChromePolicy` whenever the hosting window attaches or toggles fullscreen.
public struct MacWindowChromeConfigurator: NSViewRepresentable {
    public var isFullscreen: Bool

    public init(isFullscreen: Bool) {
        self.isFullscreen = isFullscreen
    }

    public func makeNSView(context: Context) -> ChromeObserverView {
        let view = ChromeObserverView()
        view.isFullscreen = isFullscreen
        return view
    }

    public func updateNSView(_ nsView: ChromeObserverView, context: Context) {
        nsView.isFullscreen = isFullscreen
        nsView.applyWindowPolicy()
    }

    public final class ChromeObserverView: NSView {
        public var isFullscreen: Bool = false

        public override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            applyWindowPolicy()
        }

        public func applyWindowPolicy() {
            guard let window else { return }
            let fullscreen = isFullscreen
            Task { @MainActor in
                MacWindowChromePolicy.configure(window, isFullscreen: fullscreen)
            }
        }
    }
}

/// Native AppKit drag surface allowing users to drag the window directly from custom glass regions.
public struct MacWindowDragRegion: NSViewRepresentable {
    public init() {}

    public func makeNSView(context: Context) -> DragHandleNSView {
        DragHandleNSView()
    }

    public func updateNSView(_ nsView: DragHandleNSView, context: Context) {}

    public final class DragHandleNSView: NSView {
        public override var mouseDownCanMoveWindow: Bool { true }

        public override func mouseDown(with event: NSEvent) {
            window?.performDrag(with: event)
        }
    }
}
#endif

