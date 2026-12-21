// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import Foundation

public struct PlaylistSummary: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let name: String
    public let sourceKind: String
    public let sourceUrl: String?
    public let epgUrl: String?
    public let maxConnections: Int
    public let channelCount: Int
    public let updatedAt: Int64
}

public struct GroupSummary: Codable, Identifiable, Hashable, Sendable {
    public var id: String { name }
    public let name: String
    public let channelCount: Int
}

public struct ChannelRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let playlistId: Int64
    public let name: String
    public let groupName: String
    public let tvgId: String?
    public let matchedEpgId: String?
    public let logoUrl: String?
    public let hasCatchup: Bool
    public let catchupDays: Int
    public var isFavorite: Bool
    public var preferredStreamIdx: Int
    public var activeUrl: String
    public let activeUserAgent: String?
    public let activeReferer: String?
    public let streamCount: Int
}

public struct StreamRoute: Codable, Identifiable, Hashable, Sendable {
    public var id: Int { index }
    public let index: Int
    public let url: String
    public let label: String?
    public let userAgent: String?
    public let referer: String?

    public var displayTitle: String {
        if let label, !label.isEmpty {
            return label
        }
        return "Line \(index + 1)"
    }
}

public struct XtreamApiUrls: Decodable, Sendable {
    public let authUrl: String
    public let categoriesUrl: String
    public let liveStreamsUrl: String
    public let xmltvUrl: String
}

public struct EpgImportSummary: Decodable, Sendable {
    public let channelsParsed: Int
    public let programmesImported: Int
    public let matchedChannels: Int
}

public struct NowPlayingItem: Codable, Identifiable, Hashable, Sendable {
    public var id: Int64 { channelId }
    public let channelId: Int64
    public let title: String
    public let subtitle: String?
    public let startTs: Int64
    public let stopTs: Int64
    public let nextTitle: String?
    public let nextStartTs: Int64?

    public func progress(at nowTs: Int64) -> Double {
        let span = Double(stopTs - startTs)
        guard span > 0 else { return 0 }
        return min(1.0, max(0.0, Double(nowTs - startTs) / span))
    }
}

public struct ChannelProgrammeRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let startTs: Int64
    public let stopTs: Int64
    public let title: String
    public let subtitle: String?
    public let description: String?
    public let category: String?
    public let isLive: Bool
    public let catchupUrl: String?

    public var startDate: Date { Date(timeIntervalSince1970: TimeInterval(startTs)) }
    public var stopDate: Date { Date(timeIntervalSince1970: TimeInterval(stopTs)) }
}

public struct ProgrammeSearchHit: Codable, Identifiable, Hashable, Sendable {
    public var id: Int64 { programmeId }
    public let programmeId: Int64
    public let channelId: Int64
    public let channelName: String
    public let groupName: String
    public let startTs: Int64
    public let stopTs: Int64
    public let title: String
    public let subtitle: String?
    public let category: String?
    public let isLive: Bool
    public let catchupUrl: String?

    public var startDate: Date { Date(timeIntervalSince1970: TimeInterval(startTs)) }
    public var stopDate: Date { Date(timeIntervalSince1970: TimeInterval(stopTs)) }
}

public struct CatchupPlaybackContext: Equatable, Sendable {
    public let programmeId: Int64
    public let title: String
    public let startTs: Int64
    public let stopTs: Int64
    public let catchupUrl: String
}

public struct HlsSegmentItem: Decodable, Sendable {
    public let sequence: UInt64
    public let uri: String
    public let duration: Double
    public let discontinuity: Bool
}

public struct HlsIngestResponse: Decodable, Sendable {
    public let kind: String
    public let uri: String?
    public let bandwidth: UInt64?
    public let videoRange: String?
    public let reason: String?
    public let targetDuration: Double?
    public let isEndlist: Bool?
    public let segments: [HlsSegmentItem]?
}

public enum EnginePreference: String, CaseIterable, Identifiable, Sendable {
    case autoHybrid = "Auto (Hybrid)"
    case forceRust = "Force Rust Core"
    case forceAVPlayer = "Force AVPlayer"

    public var id: String { rawValue }
}

public enum HdrModePreference: String, CaseIterable, Identifiable, Sendable {
    case auto = "Auto HDR / EDR"
    case preferDolbyVision = "Prefer Dolby Vision"
    case preferHdr10 = "Prefer HDR10 / PQ"
    case preferHlg = "Prefer HLG"
    case forceSdr = "Force SDR"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .auto:
            return "auto"
        case .preferDolbyVision:
            return "dolby_vision"
        case .preferHdr10:
            return "hdr10"
        case .preferHlg:
            return "hlg"
        case .forceSdr:
            return "sdr"
        }
    }

    public static func fromCode(_ raw: String) -> HdrModePreference {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "dolby_vision", "dv", "dovi":
            return .preferDolbyVision
        case "hdr10", "hdr10+", "pq":
            return .preferHdr10
        case "hlg":
            return .preferHlg
        case "sdr", "force_sdr":
            return .forceSdr
        default:
            return .auto
        }
    }
}

public struct AudioTrackItem: Codable, Identifiable, Equatable, Hashable, Sendable {
    public var id: Int { index }
    public let index: Int
    public let pid: UInt16
    public let codecId: UInt32
    public let codec: String
    public let language: String?
    public let isAtmos: Bool

    public var displayTitle: String {
        let lang = (language?.isEmpty == false) ? language!.uppercased() : "Track \(index + 1)"
        return "\(lang) · \(codec)"
    }
}

public struct AudioTrackListResponse: Decodable, Sendable {
    public let selectedIndex: Int
    public let tracks: [AudioTrackItem]
}

public enum ActiveEngineKind: String, Sendable {
    case idle = "IDLE"
    case rustSampleBuffer = "RUST CORE"
    case avPlayer = "AVPLAYER"
}

public struct PlaybackDiagnostics: Sendable {
    public var activeEngine: ActiveEngineKind = .idle
    public var fallbackReason: String?
    public var videoCodec: String = "—"
    public var width: UInt32 = 0
    public var height: UInt32 = 0
    public var bitDepth: UInt8 = 0
    public var isInterlaced: Bool = false
    public var usingMetalDeinterlacer: Bool = false
    public var hdrBadge: String = ""
    public var audioSummary: String = "—"
    public var playbackRate: Float = 1.0
    public var bufferedMs: Double = 0
    public var bitrateMbps: Double = 0
    public var tsPackets: UInt64 = 0
    public var ccDiscontinuities: UInt64 = 0
    public var startupLatencyMs: Double?

    public var resolutionSummary: String {
        guard width > 0 && height > 0 else { return "—" }
        let scan = isInterlaced ? (usingMetalDeinterlacer ? "i→p Metal" : "i") : "p"
        if !hdrBadge.isEmpty {
            return "\(width)×\(height)\(scan) · \(bitDepth)-bit · \(hdrBadge)"
        }
        let depth = bitDepth > 8 ? " · \(bitDepth)-bit" : ""
        return "\(width)×\(height)\(scan)\(depth)"
    }
}

public struct AppSettingsRecord: Codable, Equatable, Sendable {
    public var mcpEnabled: Bool
    public var mcpPort: Int
    public var mcpAllowLan: Bool
    public var enginePreference: String
    public var hdrPreference: String?
    public var preferredAudioLanguage: String?
    public var defaultVolume: Float
    public var liveSnapshotsEnabled: Bool
    public var showDiagnosticsHud: Bool
    public var targetBufferMs: Int
    public var customUserAgent: String?
}

public struct McpCommandRecord: Decodable, Sendable {
    public let cmd: String
    public let channelId: Int64?
    public let routeIndex: Int?
    public let slot: Int?
    public let action: String?
    public let volume: Double?
    public let muted: Bool?
    public let enginePreference: String?
    public let hdrPreference: String?
    public let audioTrackIndex: Int?
    public let multiViewEnabled: Bool?
    public let focusedSlot: Int?
    public let showDiagnosticsHud: Bool?
    public let showEpg: Bool?
    public let startTs: Int64?
    public let stopTs: Int64?
    public let title: String?
    public let catchupUrl: String?
    public let name: String?
    public let url: String?
    public let epgUrl: String?
    public let serverUrl: String?
    public let username: String?
    public let password: String?
    public let playlistId: Int64?
    public let settings: AppSettingsRecord?
}

public struct McpPlayerStatusPayload: Encodable, Sendable {
    public let isPlaying: Bool
    public let isMuted: Bool
    public let volume: Float
    public let enginePreference: String
    public let hdrPreference: String
    public let activeEngine: String
    public let multiViewEnabled: Bool
    public let focusedSlot: Int
    public let showDiagnosticsHud: Bool
    public let showEpg: Bool
    public let currentChannelId: Int64?
    public let currentChannelName: String?
    public let currentGroupName: String?
    public let currentStreamUrl: String?
    public let activeRouteIndex: Int
    public let catchupTitle: String?
    public let bitrateMbps: Double
    public let resolution: String?
    public let hdrFormat: String?
    public let audioCodec: String?
    public let audioTrackIndex: Int
}
