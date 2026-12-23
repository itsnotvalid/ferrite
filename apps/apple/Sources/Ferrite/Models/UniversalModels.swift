// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

import Foundation
import SwiftUI

public enum WorkspaceTab: String, CaseIterable, Identifiable, Sendable {
    case library = "Library"
    case video = "Video"
    case liveTV = "Live TV"
    case tvGuide = "TV Guide"
    case shares = "Files & Shares"
    case plugins = "Plugins"
    case settings = "Settings"

    public var id: String { rawValue }

    public var code: String {
        switch self {
        case .library: return "library"
        case .video: return "video"
        case .liveTV: return "live_tv"
        case .tvGuide: return "tv_guide"
        case .shares: return "shares"
        case .plugins: return "plugins"
        case .settings: return "settings"
        }
    }

    public var shortToolbarTitle: String {
        switch self {
        case .library: return "Library"
        case .video: return "Video"
        case .liveTV: return "Live TV"
        case .tvGuide: return "Guide"
        case .shares: return "Shares"
        case .plugins: return "Plugins"
        case .settings: return "Settings"
        }
    }

    public var systemImage: String {
        switch self {
        case .library: return "film.stack"
        case .video: return "play.rectangle.fill"
        case .liveTV: return "tv"
        case .tvGuide: return "calendar.day.timeline.left"
        case .shares: return "externaldrive.connected.to.line.below"
        case .plugins: return "puzzlepiece.extension"
        case .settings: return "gearshape"
        }
    }
}

public enum AppThemeMode: String, CaseIterable, Identifiable, Sendable {
    case system = "system"
    case darkCinema = "dark_cinema"
    case amoledBlack = "amoled_black"
    case light = "light"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .system: return "System"
        case .darkCinema: return "Dark Cinema"
        case .amoledBlack: return "AMOLED Pure Black"
        case .light: return "Light"
        }
    }

    public var colorScheme: ColorScheme? {
        switch self {
        case .system: return nil
        case .darkCinema, .amoledBlack: return .dark
        case .light: return .light
        }
    }
}

public enum AccentPalette: String, CaseIterable, Identifiable, Sendable {
    case amber, blue, emerald, crimson, violet

    public var id: String { rawValue }

    public var displayName: String { rawValue.capitalized }

    public var color: Color {
        switch self {
        case .amber: return .orange
        case .blue: return .blue
        case .emerald: return .green
        case .crimson: return .red
        case .violet: return .purple
        }
    }
}

public enum AudioOutputMode: String, CaseIterable, Identifiable, Sendable {
    case auto = "auto"
    case stereo = "stereo"
    case surround = "surround"
    case passthrough = "passthrough"
    case spatial = "spatial"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .auto: return "Auto"
        case .stereo: return "Stereo Downmix"
        case .surround: return "Surround 5.1 / 7.1 Bed"
        case .passthrough: return "HDMI Passthrough (IEC 61937)"
        case .spatial: return "Spatial Audio (OS Output)"
        }
    }
}

public struct EngineCapabilitiesRecord: Codable, Sendable {
    public let version: String
    public let engineBackend: String
    public let vvcEnabled: Bool
    public let patentHdrEnabled: Bool
    public let mpvRuntimeAvailable: Bool
    public let videoFormatCount: Int
    public let hdrDefaultCount: Int
    public let audioSoftwareBedCount: Int
    public let ac4Policy: String
    public let spatialObjectsPolicy: String
    public let dolbyVisionPolicy: String
    public let discPolicy: String
    public let ffmpegFallbackPolicy: String
}

public enum UpscalingMode: String, CaseIterable, Identifiable, Sendable {
    case off = "off"
    case lanczos = "lanczos"
    case aiCas = "ai_cas"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .off: return "Off (Bilinear)"
        case .lanczos: return "Lanczos-3 Sharp"
        case .aiCas: return "AI / Spatial CAS"
        }
    }
}

public enum SkipSegmentMode: String, CaseIterable, Identifiable, Sendable {
    case off = "off"
    case button = "button"
    case auto = "auto"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .off: return "Off"
        case .button: return "Show Skip Button"
        case .auto: return "Auto-Skip"
        }
    }
}

public enum CloudSyncMode: String, CaseIterable, Identifiable, Sendable {
    case off = "off"
    case icloud = "icloud"
    case webdav = "webdav"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .off: return "Off (Local Only)"
        case .icloud: return "iCloud Sync"
        case .webdav: return "WebDAV / Cloud JSON"
        }
    }
}

public struct MediaShareRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let name: String
    public let protocolName: String
    public let endpointUrl: String
    public let username: String?
    public let hasToken: Bool?
    public let rootPath: String
    public let isLocked: Bool
    public let itemCount: Int
    public let updatedAt: Int64

    enum CodingKeys: String, CodingKey {
        case id, name, endpointUrl, username, hasToken, rootPath, isLocked, itemCount, updatedAt
        case protocolName = "protocol"
    }
}

public struct MediaItemRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let shareId: Int64?
    public let remoteId: String?
    public let mediaKind: String
    public let title: String
    public let cleanTitle: String
    public let seriesTitle: String?
    public let seasonNum: Int?
    public let episodeNum: Int?
    public let year: Int?
    public let durationMs: Int64
    public let positionMs: Int64
    public let isWatched: Bool
    public let isFavorite: Bool
    public let userRating: Int
    public let contentRating: String?
    public let overview: String?
    public let genres: String?
    public let posterUrl: String?
    public let backdropUrl: String?
    public let trailerUrl: String?
    public let streamUrl: String
    public let subtitleUrl: String?
    public let containerExt: String?
    public let videoCodec: String?
    public let hdrTag: String?
    public let audioTag: String?
    public let resolutionTag: String?
    public let tmdbId: String?
    public let imdbId: String?
    public let introStartMs: Int64?
    public let introEndMs: Int64?
    public let creditsStartMs: Int64?
    public let creditsEndMs: Int64?
    public let lastPlayedAt: Int64
    public let updatedAt: Int64

    public var progressFraction: Double {
        guard durationMs > 0 else { return 0 }
        return min(1.0, max(0.0, Double(positionMs) / Double(durationMs)))
    }
}

public struct CollectionRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: Int64
    public let name: String
    public let kind: String
    public let description: String?
    public let shuffleEnabled: Bool
    public let loopMode: String
    public let itemCount: Int
    public let updatedAt: Int64
}

public struct TvGuideChannelRow: Codable, Identifiable, Hashable, Sendable {
    public var id: Int64 { channel.id }
    public let channel: ChannelRecord
    public let programmes: [ChannelProgrammeRecord]
}

public struct SubtitleCandidateRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let language: String
    public let release: String
    public let format: String
    public let downloadUrl: String?
    public let provider: String
}

public struct SkipSegmentsRecord: Codable, Sendable {
    public let itemId: Int64
    public let introStartMs: Int64?
    public let introEndMs: Int64?
    public let creditsStartMs: Int64?
    public let creditsEndMs: Int64?
    public let source: String
}

public struct PluginMenuItemRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let title: String
    public let shortcut: String?
    public let actionType: String
    public let actionTarget: String
}

public struct PluginRecord: Codable, Identifiable, Hashable, Sendable {
    public var id: String { identifier }
    public let identifier: String
    public let name: String
    public let version: String
    public let author: String
    public let description: String
    public let permissions: [String]
    public let events: [String]
    public let menuItems: [PluginMenuItemRecord]
    public let enabled: Bool
    public let isBuiltin: Bool
}

public struct PluginEffectRecord: Codable, Sendable {
    public let pluginId: String
    public let kind: String
    public let message: String
}

public struct SendToTvPeerRecord: Codable, Identifiable, Hashable, Sendable {
    public let id: String
    public let name: String
    public let endpointUrl: String
    public let platform: String
}

public struct SendToTvCommandRecord: Codable, Sendable {
    public let kind: String
    public let url: String?
    public let title: String?
    public let subtitleUrl: String?
    public let positionMs: Int64
    public let message: String?
}

public struct BackupRestoreSummaryRecord: Codable, Sendable {
    public let settingsRestored: Bool
    public let playlistsRestored: Int
    public let sharesRestored: Int
    public let mediaItemsRestored: Int
    public let collectionsRestored: Int
    public let pluginsRestored: Int
}

public struct ShareScanSummaryRecord: Codable, Sendable {
    public let shareId: Int64
    public let protocolName: String
    public let itemsIndexed: Int
    public let message: String

    enum CodingKeys: String, CodingKey {
        case shareId, itemsIndexed, message
        case protocolName = "protocol"
    }
}

public struct SupportedShareProtocol: Identifiable, Hashable, Sendable {
    public let code: String
    public let label: String
    public let category: String
    public let placeholderURL: String
    public var id: String { code }

    public static let all: [SupportedShareProtocol] = [
        .init(code: "local", label: "Local Folder / File", category: "Local", placeholderURL: "/Users/me/Movies"),
        .init(code: "smb", label: "SMB / Samba (Mounted)", category: "Network", placeholderURL: "/Volumes/NAS/Movies"),
        .init(code: "nfs", label: "NFS Share (Mounted)", category: "Network", placeholderURL: "/Volumes/NFS/Media"),
        .init(code: "sftp", label: "SFTP Share (Mounted)", category: "Network", placeholderURL: "/Volumes/SFTP/Media"),
        .init(code: "webdav", label: "WebDAV / OpenList / AList", category: "Network", placeholderURL: "http://nas.local:5244/dav"),
        .init(code: "dlna", label: "UPnP / DLNA MediaServer", category: "Network", placeholderURL: "http://192.168.1.2:8200/ctl/ContentDir"),
        .init(code: "ftp", label: "FTP", category: "Network", placeholderURL: "ftp://192.168.1.10:21/Movies"),
        .init(code: "ftps", label: "FTPS / FTPES", category: "Network", placeholderURL: "https://nas.local/ftps-bridge"),
        .init(code: "http_dir", label: "HTTP / HTTPS Autoindex", category: "Network", placeholderURL: "http://192.168.1.10/media/"),
        .init(code: "wifi_drive", label: "Wi-Fi Travel Drive (AirStash/SanDisk)", category: "Network", placeholderURL: "http://192.168.11.1/"),
        .init(code: "plex", label: "Plex Media Server", category: "Media Server", placeholderURL: "http://192.168.1.20:32400"),
        .init(code: "jellyfin", label: "Jellyfin", category: "Media Server", placeholderURL: "http://192.168.1.20:8096"),
        .init(code: "emby", label: "Emby", category: "Media Server", placeholderURL: "http://192.168.1.20:8096"),
        .init(code: "gdrive", label: "Google Drive", category: "Cloud", placeholderURL: "root"),
        .init(code: "dropbox", label: "Dropbox", category: "Cloud", placeholderURL: "/"),
        .init(code: "onedrive", label: "OneDrive", category: "Cloud", placeholderURL: "root"),
        .init(code: "box", label: "Box", category: "Cloud", placeholderURL: "0"),
        .init(code: "pcloud", label: "pCloud", category: "Cloud", placeholderURL: "/"),
        .init(code: "yandex", label: "Yandex.Disk", category: "Cloud", placeholderURL: "/"),
        .init(code: "aliyun", label: "Aliyun Drive (WebDAV/OpenList)", category: "Cloud", placeholderURL: "http://localhost:5244/dav/aliyun"),
        .init(code: "mega", label: "MEGA (WebDAV/OpenList)", category: "Cloud", placeholderURL: "http://localhost:5244/dav/mega"),
        .init(code: "drive123", label: "123 Drive (WebDAV/OpenList)", category: "Cloud", placeholderURL: "http://localhost:5244/dav/123"),
        .init(code: "drive115", label: "115 Drive (WebDAV/OpenList)", category: "Cloud", placeholderURL: "http://localhost:5244/dav/115"),
        .init(code: "baidu", label: "Baidu NetDisk (WebDAV/OpenList)", category: "Cloud", placeholderURL: "http://localhost:5244/dav/baidu"),
        .init(code: "guangyapan", label: "GuangYaPan (WebDAV/OpenList)", category: "Cloud", placeholderURL: "http://localhost:5244/dav/guangyapan"),
    ]
}
