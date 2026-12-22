// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

/// Compact, content-hugging Liquid Glass playback statistics overlay.
/// Displays incoming video/audio stream codecs (`INCOMING`) and decoded surface/PCM output (`FORMAT`),
/// wrapping long values cleanly instead of stretching across the entire playback stage.
public struct DiagnosticsHUDView: View {
    public let diagnostics: PlaybackDiagnostics

    public init(diagnostics: PlaybackDiagnostics) {
        self.diagnostics = diagnostics
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            LiquidGlassFlowLayout(horizontalSpacing: 6, verticalSpacing: 5) {
                hudPill(diagnostics.activeEngine.rawValue, color: badgeColor)
                hudPill(diagnostics.decodeBackendBadge, color: .purple)
                hudPill("SIMD", color: .blue)

                if !diagnostics.hdrBadge.isEmpty {
                    hudPill(diagnostics.hdrBadge, color: .cyan)
                }

                if let startup = diagnostics.startupLatencyMs {
                    Text(String(format: "Zap %.0f ms", startup))
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .padding(.vertical, 2)
                }

                if let reason = diagnostics.fallbackReason, !reason.isEmpty {
                    Text("(\(reason))")
                        .font(.system(size: 9.5, design: .monospaced))
                        .foregroundStyle(.orange)
                        .lineLimit(1)
                }
            }

            Divider().opacity(0.28)

            Grid(alignment: .topLeading, horizontalSpacing: 10, verticalSpacing: 4) {
                GridRow {
                    hudLabel("INCOMING")
                    hudValue(diagnostics.effectiveIncomingCodec)
                }
                GridRow {
                    hudLabel("FORMAT")
                    hudValue(diagnostics.effectivePlaybackFormat)
                }
                GridRow {
                    hudLabel("VIDEO")
                    hudValue(diagnostics.resolutionSummary)
                }
                GridRow {
                    hudLabel("AUDIO")
                    hudValue(diagnostics.formattedAudioSpec)
                }
                GridRow {
                    hudLabel("DECODER")
                    hudValue(
                        diagnostics.decoderName.isEmpty || diagnostics.decoderName == "—"
                            ? diagnostics.decodeBackendBadge
                            : diagnostics.decoderName
                    )
                }
                GridRow {
                    hudLabel("STREAM")
                    if diagnostics.tsPackets > 0 {
                        hudValue(
                            String(
                                format: "%.2f Mbps · %.2f× · Buf %.0f ms · %llu TS · %llu CC",
                                diagnostics.bitrateMbps,
                                diagnostics.playbackRate,
                                diagnostics.bufferedMs,
                                diagnostics.tsPackets,
                                diagnostics.ccDiscontinuities
                            )
                        )
                    } else {
                        hudValue(
                            String(
                                format: "%.2f Mbps · %.2f× · Buf %.0f ms · %d drops",
                                diagnostics.bitrateMbps,
                                diagnostics.playbackRate,
                                diagnostics.bufferedMs,
                                diagnostics.droppedFrames
                            )
                        )
                    }
                }
                GridRow {
                    hudLabel("SYSTEM")
                    hudValue(diagnostics.systemUsageSummary)
                }
                if !diagnostics.networkBadge.isEmpty {
                    GridRow {
                        hudLabel("NET")
                        hudValue(diagnostics.networkBadge)
                    }
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: 345, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
        .liquidGlassCard(cornerRadius: 15)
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

    private func hudPill(_ text: String, color: Color) -> some View {
        Text(text)
            .font(.system(size: 9.5, weight: .bold, design: .monospaced))
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(color.opacity(0.24), in: Capsule())
            .foregroundStyle(color)
    }

    private func hudLabel(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 9.5, weight: .semibold, design: .monospaced))
            .foregroundStyle(.secondary)
            .frame(width: 58, alignment: .leading)
    }

    private func hudValue(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 10.5, weight: .medium, design: .monospaced))
            .foregroundStyle(.primary)
            .multilineTextAlignment(.leading)
            .lineLimit(3)
            .fixedSize(horizontal: false, vertical: true)
    }
}
