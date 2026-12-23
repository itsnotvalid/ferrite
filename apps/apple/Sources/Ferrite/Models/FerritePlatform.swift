// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

public enum FerritePlatform {
    public static var osLabel: String {
        #if os(macOS)
        return "macOS"
        #elseif os(tvOS)
        return "tvOS"
        #elseif os(iOS)
        return "iOS"
        #else
        return "Apple"
        #endif
    }

    public static var defaultUserAgent: String {
        "Ferrite/0.3 (\(osLabel))"
    }
}

public extension View {
    @ViewBuilder
    func ferriteRoundedTextField() -> some View {
        #if os(tvOS)
        self
        #else
        self.textFieldStyle(.roundedBorder)
        #endif
    }

    @ViewBuilder
    func ferriteBorderlessButton() -> some View {
        #if os(tvOS)
        self.buttonStyle(.plain)
        #else
        self.buttonStyle(.borderless)
        #endif
    }

    @ViewBuilder
    func ferriteCompactMenu() -> some View {
        #if os(macOS)
        self.menuStyle(.borderlessButton)
        #else
        self
        #endif
    }

    @ViewBuilder
    func ferriteSmallControl() -> some View {
        #if os(tvOS)
        self
        #else
        self.controlSize(.small)
        #endif
    }

    @ViewBuilder
    func ferriteMiniControl() -> some View {
        #if os(tvOS)
        self
        #else
        self.controlSize(.mini)
        #endif
    }

    @ViewBuilder
    func ferriteBarBackground() -> some View {
        #if os(tvOS)
        self.background(.thinMaterial)
        #else
        self.background(.ultraThinMaterial)
        #endif
    }
}
