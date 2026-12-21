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
        .padding(12)
        .frame(minWidth: 310, alignment: .leading)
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
