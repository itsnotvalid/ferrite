// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

/// Dedicated 2D Multi-Channel × Timeline TV Guide grid (`Channels × Time`),
/// with live crimson time needle, instant live tune, and 1-click catch-up replay.
public struct TVGuideGridView: View {
    @Bindable public var viewModel: AppViewModel
    private let channelColWidth: CGFloat = 176
    private let pixelsPerMinute: CGFloat = 3.6
    private let rowHeight: CGFloat = 58
    private let windowHours: Int64 = 6

    private var windowStartTs: Int64 {
        let now = viewModel.nowTimestamp
        return (now - 1_800) / 1_800 * 1_800
    }

    private var windowEndTs: Int64 {
        windowStartTs + windowHours * 3_600
    }

    private var timelineWidth: CGFloat {
        CGFloat(windowHours * 60) * pixelsPerMinute
    }

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        VStack(spacing: 0) {
            HStack {
                Label("TV Guide", systemImage: "calendar.day.timeline.left")
                    .font(.title3.bold())
                Spacer()
                Button {
                    viewModel.universal.reloadTvGuideGrid(
                        catalog: viewModel.catalog,
                        playlistId: viewModel.selectedPlaylistId
                    )
                } label: {
                    Label("Refresh", systemImage: "arrow.clockwise")
                }
                .buttonStyle(.bordered)
                Button {
                    let urls = viewModel.playlists.compactMap(\.epgUrl).filter { !$0.isEmpty }
                    Task { await viewModel.syncEPGURLs(urls) }
                } label: {
                    Label("Sync XMLTV", systemImage: "arrow.triangle.2.circlepath")
                }
                .buttonStyle(.borderedProminent)
            }
            .padding()

            Divider()

            if viewModel.universal.tvGuideRows.isEmpty {
                ContentUnavailableView(
                    "No TV Guide Data",
                    systemImage: "calendar.badge.exclamationmark",
                    description: Text("Import an M3U/Xtream lineup and sync an XMLTV EPG source to view the multi-channel schedule grid.")
                )
            } else {
                ScrollView([.vertical, .horizontal]) {
                    LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
                        Section {
                            ForEach(viewModel.universal.tvGuideRows) { row in
                                guideRowView(row)
                                Divider()
                            }
                        } header: {
                            timeHeaderRow
                        }
                    }
                }
            }
        }
        .onAppear {
            viewModel.universal.reloadTvGuideGrid(
                catalog: viewModel.catalog,
                playlistId: viewModel.selectedPlaylistId
            )
        }
    }

    private var timeHeaderRow: some View {
        HStack(spacing: 0) {
            Text("Channel")
                .font(.caption.bold())
                .foregroundStyle(.secondary)
                .frame(width: channelColWidth, height: 34, alignment: .leading)
                .padding(.horizontal, 10)
                .ferriteBarBackground()

            ZStack(alignment: .leading) {
                HStack(spacing: 0) {
                    let slotCount = Int(windowHours * 2)
                    ForEach(0..<slotCount, id: \.self) { idx in
                        let ts = windowStartTs + Int64(idx * 1_800)
                        let dt = Date(timeIntervalSince1970: TimeInterval(ts))
                        Text(dt, style: .time)
                            .font(.caption.monospacedDigit().weight(.medium))
                            .foregroundStyle(.secondary)
                            .padding(.leading, 6)
                            .frame(width: 30 * pixelsPerMinute, height: 34, alignment: .leading)
                            .overlay(alignment: .leading) {
                                Rectangle().fill(Color.secondary.opacity(0.25)).frame(width: 1)
                            }
                    }
                }

                liveNeedle(height: 34)
            }
            .frame(width: timelineWidth, height: 34)
            .ferriteBarBackground()
        }
    }

    private func guideRowView(_ row: TvGuideChannelRow) -> some View {
        HStack(spacing: 0) {
            Button {
                viewModel.selectChannel(row.channel)
                viewModel.universal.activeTab = .liveTV
            } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.channel.name)
                        .font(.subheadline.weight(.semibold))
                        .lineLimit(1)
                    Text(row.channel.groupName)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
                .frame(width: channelColWidth, height: rowHeight, alignment: .leading)
                .padding(.horizontal, 10)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .background(Color.secondary.opacity(0.08))

            ZStack(alignment: .leading) {
                if row.programmes.isEmpty {
                    Text("Live stream — tap channel to watch")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                        .padding(.leading, 12)
                } else {
                    ForEach(row.programmes) { prog in
                        programmeBlock(row: row, prog: prog)
                    }
                }

                liveNeedle(height: rowHeight)
            }
            .frame(width: timelineWidth, height: rowHeight, alignment: .leading)
        }
    }

    private func programmeBlock(row: TvGuideChannelRow, prog: ChannelProgrammeRecord) -> some View {
        let clampedStart = max(prog.startTs, windowStartTs)
        let clampedStop = min(prog.stopTs, windowEndTs)
        let offsetMin = Double(clampedStart - windowStartTs) / 60.0
        let durMin = max(8.0, Double(clampedStop - clampedStart) / 60.0)
        let x = CGFloat(offsetMin) * pixelsPerMinute
        let w = max(48, CGFloat(durMin) * pixelsPerMinute - 2)

        return Button {
            viewModel.playProgramme(prog, on: row.channel)
            viewModel.universal.activeTab = .liveTV
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    if prog.isLive {
                        Circle().fill(Color.red).frame(width: 6, height: 6)
                    }
                    Text(prog.title)
                        .font(.caption.weight(prog.isLive ? .bold : .medium))
                        .lineLimit(1)
                }
                HStack(spacing: 4) {
                    Text(prog.startDate, style: .time)
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                    if prog.catchupUrl != nil && !prog.isLive {
                        Text("Catch-Up")
                            .font(.system(size: 9, weight: .bold))
                            .padding(.horizontal, 4)
                            .padding(.vertical, 1)
                            .background(Color.accentColor.opacity(0.22), in: Capsule())
                    }
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .frame(width: w, height: rowHeight - 6, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 7)
                    .fill(prog.isLive ? Color.accentColor.opacity(0.22) : Color.secondary.opacity(0.12))
            )
            .overlay(
                RoundedRectangle(cornerRadius: 7)
                    .stroke(prog.isLive ? Color.accentColor.opacity(0.6) : Color.secondary.opacity(0.18), lineWidth: 1)
            )
        }
        .buttonStyle(.plain)
        .offset(x: x + 1)
    }

    private func liveNeedle(height: CGFloat) -> some View {
        let now = viewModel.nowTimestamp
        let offsetMin = Double(now - windowStartTs) / 60.0
        let x = CGFloat(offsetMin) * pixelsPerMinute
        return Group {
            if x >= 0 && x <= timelineWidth {
                Rectangle()
                    .fill(Color.red)
                    .frame(width: 2, height: height)
                    .offset(x: x)
            }
        }
    }
}
