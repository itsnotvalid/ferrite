// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

public struct DiagnosticsHUDView: View {
    public let diagnostics: PlaybackDiagnostics

    public init(diagnostics: PlaybackDiagnostics) {
        self.diagnostics = diagnostics
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(diagnostics.activeEngine.rawValue)
                    .font(.system(size: 11, weight: .bold, design: .monospaced))
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(badgeColor.opacity(0.25))
                    .foregroundStyle(badgeColor)
                    .clipShape(Capsule())

                Text(diagnostics.decodeBackendBadge)
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Color.purple.opacity(0.24))
                    .foregroundStyle(.purple)
                    .clipShape(Capsule())

                Text("SIMD")
                    .font(.system(size: 10, weight: .bold, design: .monospaced))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Color.blue.opacity(0.22))
                    .foregroundStyle(.blue)
                    .clipShape(Capsule())

                if !diagnostics.hdrBadge.isEmpty {
                    Text(diagnostics.hdrBadge)
                        .font(.system(size: 10, weight: .bold, design: .monospaced))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2)
                        .background(Color.cyan.opacity(0.22))
                        .foregroundStyle(.cyan)
                        .clipShape(Capsule())
                }

                if let startup = diagnostics.startupLatencyMs {
                    Text(String(format: "Zap %.0f ms", startup))
                        .font(.system(size: 11, weight: .semibold, design: .monospaced))
                        .foregroundStyle(.secondary)
                }

                if let reason = diagnostics.fallbackReason {
                    Text("(\(reason))")
                        .font(.system(size: 10, design: .monospaced))
                        .foregroundStyle(.orange)
                }
            }

            Divider().opacity(0.35)

            Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 4) {
                GridRow {
                    hudLabel("VIDEO")
                    hudValue("\(diagnostics.videoCodec) · \(diagnostics.resolutionSummary)")
                }
                if diagnostics.activeEngine == .rustSampleBuffer {
                    GridRow {
                        hudLabel("AUDIO")
                        hudValue(diagnostics.audioSummary)
                    }
                    GridRow {
                        hudLabel("CLOCK")
                        hudValue(
                            String(
                                format: "%.2f× PI · Buffer %.0f ms",
                                diagnostics.playbackRate,
                                diagnostics.bufferedMs
                            )
                        )
                    }
                    GridRow {
                        hudLabel("STREAM")
                        hudValue(
                            String(
                                format: "%.2f Mbps · %llu TS · %llu CC loss",
                                diagnostics.bitrateMbps,
                                diagnostics.tsPackets,
                                diagnostics.ccDiscontinuities
                            )
                        )
                    }
                } else {
                    GridRow {
                        hudLabel("STREAM")
                        hudValue(String(format: "%.2f Mbps", diagnostics.bitrateMbps))
                    }
                }
                if !diagnostics.networkBadge.isEmpty {
                    GridRow {
                        hudLabel("NET")
                        hudValue(diagnostics.networkBadge)
                    }
                }
            }
        }
        .padding(12)
        .frame(minWidth: 280, alignment: .leading)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(.white.opacity(0.14), lineWidth: 1)
        )
    }

    private var badgeColor: Color {
        switch diagnostics.activeEngine {
        case .rustSampleBuffer:
            return .green
        case .avPlayer:
            return .orange
        case .idle:
            return .secondary
        }
    }

    private func hudLabel(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 10, weight: .semibold, design: .monospaced))
            .foregroundStyle(.secondary)
    }

    private func hudValue(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 11, weight: .medium, design: .monospaced))
            .foregroundStyle(.primary)
    }
}
