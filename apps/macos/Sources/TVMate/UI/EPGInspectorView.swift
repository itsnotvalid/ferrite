// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import SwiftUI

public struct EPGInspectorView: View {
    @Bindable public var viewModel: AppViewModel

    private enum GuideTab: String, CaseIterable, Identifiable {
        case schedule = "Channel Guide"
        case discover = "What's On"
        var id: String { rawValue }
    }

    @State private var activeTab: GuideTab = .schedule
    @State private var customEPGURL: String = ""
    @State private var showEPGURLInput: Bool = false

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateStyle = .none
        f.timeStyle = .short
        return f
    }()

    private static let dayTimeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.dateFormat = "EEE HH:mm"
        return f
    }()

    public init(viewModel: AppViewModel) {
        self.viewModel = viewModel
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            headerBar

            Picker("Guide Mode", selection: $activeTab) {
                ForEach(GuideTab.allCases) { tab in
                    Text(tab.rawValue).tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .padding(.horizontal, 12)

            if showEPGURLInput {
                epgSyncBar
            }

            switch activeTab {
            case .schedule:
                channelScheduleList
            case .discover:
                discoverProgrammesList
            }
        }
        .padding(.top, 10)
    }

    private var headerBar: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text("Programme Guide")
                    .font(.headline)
                if viewModel.isSyncingEPG {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.mini)
                        Text("Syncing XMLTV…")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                } else if let status = viewModel.epgStatusText {
                    Text(status)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            Spacer()
            Button {
                showEPGURLInput.toggle()
            } label: {
                Image(systemName: "arrow.triangle.2.circlepath")
            }
            .buttonStyle(.borderless)
            .help("Sync Custom XMLTV (.xml / .xml.gz) URL")
        }
        .padding(.horizontal, 12)
    }

    private var epgSyncBar: some View {
        HStack(spacing: 6) {
            TextField("https://…/guide.xml.gz", text: $customEPGURL)
                .textFieldStyle(.roundedBorder)
                .font(.caption)
            Button("Sync") {
                let url = customEPGURL
                showEPGURLInput = false
                Task { await viewModel.syncEPGURLs([url]) }
            }
            .controlSize(.small)
            .disabled(customEPGURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .padding(.horizontal, 12)
    }

    // MARK: - Tab 1: Selected Channel Schedule & Catch-up

    private var channelScheduleList: some View {
        Group {
            if let currentChannel = viewModel.player.currentChannel {
                if viewModel.channelSchedule.isEmpty {
                    ContentUnavailableView {
                        Label("No Guide Data", systemImage: "calendar.badge.exclamationmark")
                    } description: {
                        Text("No XMLTV programmes matched \"\(currentChannel.name)\" yet.")
                    } actions: {
                        Button("Sync XMLTV URL…") {
                            showEPGURLInput = true
                        }
                    }
                } else {
                    ScrollViewReader { proxy in
                        List(viewModel.channelSchedule) { prog in
                            programmeRow(prog, channel: currentChannel)
                                .id(prog.id)
                        }
                        .onAppear {
                            if let live = viewModel.channelSchedule.first(where: \.isLive) {
                                proxy.scrollTo(live.id, anchor: .center)
                            }
                        }
                    }
                }
            } else {
                ContentUnavailableView(
                    "No Channel Selected",
                    systemImage: "tv",
                    description: Text("Select a channel to browse its schedule and catch-up archive.")
                )
            }
        }
    }

    private func programmeRow(_ prog: ChannelProgrammeRecord, channel: ChannelRecord) -> some View {
        let isPlayingCatchup = viewModel.player.activeCatchup?.programmeId == prog.id
        return VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Text("\(Self.dayTimeFormatter.string(from: prog.startDate)) – \(Self.timeFormatter.string(from: prog.stopDate))")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)

                if prog.isLive {
                    Text("LIVE")
                        .font(.system(size: 9, weight: .bold))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Color.red.opacity(0.22), in: Capsule())
                        .foregroundStyle(.red)
                } else if isPlayingCatchup {
                    Text("REPLAYING")
                        .font(.system(size: 9, weight: .bold))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Color.orange.opacity(0.25), in: Capsule())
                        .foregroundStyle(.orange)
                }

                Spacer()

                if let _ = prog.catchupUrl {
                    Button {
                        viewModel.playProgramme(prog, on: channel)
                    } label: {
                        Label(
                            prog.isLive ? "Start Over" : "Catch-up",
                            systemImage: "clock.arrow.circlepath"
                        )
                        .font(.caption2.weight(.medium))
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.mini)
                }
            }

            Text(prog.title)
                .font(.callout.weight(prog.isLive || isPlayingCatchup ? .semibold : .regular))

            if let sub = prog.subtitle, !sub.isEmpty {
                Text(sub)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            if let desc = prog.description, !desc.isEmpty {
                Text(desc)
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
                    .lineLimit(2)
            }
        }
        .padding(.vertical, 4)
    }

    // MARK: - Tab 2: Global FTS5 Programme Discovery ("What's On")

    private var discoverProgrammesList: some View {
        VStack(spacing: 8) {
            TextField(
                "Search shows, sports, movies (FTS5)…",
                text: Binding(
                    get: { viewModel.programmeSearchQuery },
                    set: { viewModel.updateProgrammeSearch($0) }
                )
            )
            .textFieldStyle(.roundedBorder)
            .padding(.horizontal, 12)

            if viewModel.programmeSearchHits.isEmpty {
                ContentUnavailableView(
                    viewModel.programmeSearchQuery.isEmpty ? "Discover What's On" : "No Matching Programmes",
                    systemImage: "sparkle.magnifyingglass",
                    description: Text("Search across live, upcoming, and catch-up EPG programmes.")
                )
            } else {
                List(viewModel.programmeSearchHits) { hit in
                    Button {
                        viewModel.playSearchHit(hit)
                    } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(hit.channelName)
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(Color.accentColor)
                                Spacer()
                                if hit.isLive {
                                    Text("LIVE NOW")
                                        .font(.system(size: 9, weight: .bold))
                                        .foregroundStyle(.red)
                                } else if hit.catchupUrl != nil {
                                    Image(systemName: "clock.arrow.circlepath")
                                        .font(.caption2)
                                        .foregroundStyle(.orange)
                                }
                            }
                            Text(hit.title)
                                .font(.callout.weight(.medium))
                                .lineLimit(2)
                            Text("\(Self.dayTimeFormatter.string(from: hit.startDate)) – \(Self.timeFormatter.string(from: hit.stopDate))")
                                .font(.caption2.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                        .padding(.vertical, 3)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!hit.isLive && hit.catchupUrl == nil)
                }
            }
        }
    }
}
