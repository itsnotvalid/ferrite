// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

/// Multi-View 2–4 stream hardware video wall across macOS, iOS, iPadOS, and tvOS.
/// Audio follows whichever tile is focused; selecting a channel assigns it to the focused tile.
public struct MultiViewGridStage: View {
    @Bindable public var viewModel: AppViewModel

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        VStack(spacing: 0) {
            if viewModel.hasSingleConnectionLimitWarning {
                HStack(spacing: 8) {
                    Image(systemName: "exclamationmark.shield.fill")
                        .foregroundStyle(.yellow)
                    Text("Your IPTV source reports a 1-connection limit. Playing multiple simultaneous streams may disconnect other tiles.")
                        .font(.caption)
                    Spacer()
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 6)
                .background(Color.yellow.opacity(0.14))
            }

            GeometryReader { geo in
                let slots = viewModel.multiViewSlots
                let cols = [GridItem(.flexible(), spacing: 4), GridItem(.flexible(), spacing: 4)]
                let rowCount = slots.count <= 2 ? 1 : 2
                let tileHeight = max(120, (geo.size.height - CGFloat(rowCount - 1) * 4) / CGFloat(rowCount))

                LazyVGrid(columns: cols, spacing: 4) {
                    ForEach(Array(slots.enumerated()), id: \.element.id) { idx, coordinator in
                        tileWrapper(coordinator: coordinator, index: idx, height: tileHeight)
                    }
                }
            }
        }
        .background(Color.black)
    }

    @ViewBuilder
    private func tileWrapper(
        coordinator: HybridPlayerCoordinator,
        index: Int,
        height: CGFloat
    ) -> some View {
        #if os(tvOS)
        Button {
            viewModel.focusMultiViewSlot(index)
        } label: {
            tileContent(coordinator: coordinator, index: index, height: height)
        }
        .buttonStyle(.plain)
        #else
        tileContent(coordinator: coordinator, index: index, height: height)
            .onTapGesture {
                viewModel.focusMultiViewSlot(index)
            }
        #endif
    }

    private func tileContent(
        coordinator: HybridPlayerCoordinator,
        index: Int,
        height: CGFloat
    ) -> some View {
        let isFocused = viewModel.focusedSlotIndex == index
        return ZStack {
            Color.black

            switch coordinator.diagnostics.activeEngine {
            case .rustSampleBuffer:
                if coordinator.diagnostics.usingMetalDeinterlacer {
                    MetalVideoLayerView(metalLayer: coordinator.rustEngine.metalDeinterlacer.metalLayer)
                } else {
                    RustSampleBufferLayerView(displayLayer: coordinator.rustEngine.displayLayer)
                }
            case .avPlayer:
                AVPlayerContainerView(player: coordinator.avEngine.player)
            case .idle:
                VStack(spacing: 6) {
                    Image(systemName: "plus.rectangle.on.rectangle")
                        .font(.title2)
                        .foregroundStyle(.white.opacity(0.4))
                    Text("Slot \(index + 1) — Select a channel to assign")
                        .font(.caption)
                        .foregroundStyle(.white.opacity(0.55))
                }
            }

            VStack {
                HStack(spacing: 6) {
                    Image(systemName: isFocused ? "speaker.wave.2.fill" : "speaker.slash.fill")
                        .font(.caption2)
                        .foregroundStyle(isFocused ? .green : .secondary)

                    Text(coordinator.currentChannel?.name ?? "Slot \(index + 1)")
                        .font(.caption.weight(.semibold))
                        .lineLimit(1)

                    Spacer()

                    #if !os(tvOS)
                    if coordinator.currentChannel != nil {
                        Button {
                            coordinator.stop()
                            coordinator.currentChannel = nil
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.caption)
                                .foregroundStyle(.white.opacity(0.7))
                        }
                        .buttonStyle(.plain)
                    }
                    #endif
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .background(.ultraThinMaterial, in: Capsule())
                .padding(8)

                Spacer()
            }
        }
        .frame(height: height)
        .clipped()
        .overlay(
            RoundedRectangle(cornerRadius: 6)
                .strokeBorder(isFocused ? Color.accentColor : Color.white.opacity(0.12), lineWidth: isFocused ? 2.5 : 1)
        )
        .contentShape(Rectangle())
    }
}
