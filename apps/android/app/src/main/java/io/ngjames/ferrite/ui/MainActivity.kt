// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite.ui

import android.app.AlertDialog
import android.app.PictureInPictureParams
import android.app.UiModeManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.util.Rational
import android.view.GestureDetector
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.animation.OvershootInterpolator
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import io.ngjames.ferrite.CastDeviceRecord
import io.ngjames.ferrite.CatalogRepository
import io.ngjames.ferrite.ChannelProgrammeRecord
import io.ngjames.ferrite.ChannelRecord
import io.ngjames.ferrite.GroupSummary
import io.ngjames.ferrite.LanDropServer
import io.ngjames.ferrite.NowPlayingItem
import io.ngjames.ferrite.StreamRoute
import io.ngjames.ferrite.player.HybridAndroidPlayer
import io.ngjames.ferrite.player.PlaybackStats
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.abs

/**
 * Material Design 3 Expressive adaptive Android & Android TV UI:
 * - Dynamic Material You (`system_accent1_*` / `system_neutral*` on Android 12+) + curated Expressive Dark Cinema,
 *   AMOLED Black, and Light tonal container hierarchies (`28dp`/`20dp`/stadium pill geometry + spring motion).
 * - Dedicated 7-tab workspace: `Live TV`, `Video` (separate VOD tab with timeline scrubber, `-10s`/`+10s`,
 *   playback speed `0.5x–2.0x`, M3U8 resolution cap `Auto` default), `Library` (with M3U8 filter chips and
 *   per-item & bulk Delete), `TV Guide`, `Shares`, `Plugins`, and width-clamped `Settings` (`<= 760dp`).
 * - Draggable resizable sidebar/navigation rail on Tablet/Landscape, explicit `Full Screen` and `Exit Full Screen`
 *   controls, and a compact line-wrapping local `Playback Statistics` card (`Incoming Codec` + `Playback Format`,
 *   zero user telemetry or stats collection).
 */
class MainActivity : AppCompatActivity() {

    enum class WorkspaceTab(val title: String) {
        LIVE_TV("Live TV"),
        VIDEO("Video"),
        LIBRARY("Library"),
        TV_GUIDE("TV Guide"),
        SHARES("Shares"),
        PLUGINS("Plugins"),
        SETTINGS("Settings")
    }

    data class M3ExpressivePalette(
        val surface: Int,
        val surfaceContainerLowest: Int,
        val surfaceContainerLow: Int,
        val surfaceContainer: Int,
        val surfaceContainerHigh: Int,
        val surfaceContainerHighest: Int,
        val primary: Int,
        val onPrimary: Int,
        val primaryContainer: Int,
        val onPrimaryContainer: Int,
        val secondaryContainer: Int,
        val onSecondaryContainer: Int,
        val tertiaryContainer: Int,
        val onTertiaryContainer: Int,
        val errorContainer: Int,
        val onErrorContainer: Int,
        val onSurface: Int,
        val onSurfaceVariant: Int,
        val outlineVariant: Int,
        val statsSurface: Int,
        val statsAccent: Int
    )

    private val uiScope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var catalog: CatalogRepository
    private lateinit var player: HybridAndroidPlayer
    private var lanServer: LanDropServer? = null

    private var isTelevision: Boolean = false
    private var isWorkspaceVisible: Boolean = true
    private var isFullscreen: Boolean = false
    private var showStatsPane: Boolean = true
    private var themeMode: String = "dark_cinema"
    private var sidebarWidthDp: Int = 240
    private var activeTab: WorkspaceTab = WorkspaceTab.LIVE_TV

    private var subtitleScale: Float = 1.0f
    private var subtitleBgOpacity: Float = 0.68f
    private var subtitleColor: String = "#FFFFFF"
    private var subtitleStyle: String = "boxed"
    private var subtitleFontFamily: String = "system"
    private var subtitleBold: Boolean = true
    private var subtitlePosition: String = "bottom"
    private var lastVideoWidth: Int = 0
    private var lastVideoHeight: Int = 0
    private var pausedForBackground: Boolean = false
    private var mcpAllowLan: Boolean = false
    private var mcpConfiguredPort: Int = 9876

    private var activeGroupFilter: String? = null
    private var favoritesOnly: Boolean = false
    private var liveStreamProtocolFilter: String = "all"
    private var libraryFilter: String = "all"
    private var searchQuery: String = ""
    private var isScrubbingVod: Boolean = false

    private var groups: List<GroupSummary> = emptyList()
    private var channels: List<ChannelRecord> = emptyList()
    private var nowPlaying: Map<Long, NowPlayingItem> = emptyMap()

    // Programmatic Material 3 Expressive view hierarchy
    private lateinit var palette: M3ExpressivePalette
    private lateinit var rootContainer: FrameLayout
    private lateinit var surfaceView: SurfaceView
    private lateinit var workspaceShell: LinearLayout
    private lateinit var navRailContainer: LinearLayout
    private lateinit var topPortraitNavScroll: HorizontalScrollView
    private lateinit var topPortraitNavRow: LinearLayout
    private lateinit var railSplitterHandle: View
    private lateinit var workspaceContentHost: FrameLayout

    // Live TV views
    private lateinit var liveTvPane: LinearLayout
    private lateinit var groupListView: ListView
    private lateinit var channelListView: ListView
    private lateinit var liveFilterRow: LinearLayout
    private lateinit var liveSearchBox: EditText

    // Dedicated Video (VOD) tab views
    private lateinit var videoTabOverlay: LinearLayout
    private lateinit var vodTitleView: TextView
    private lateinit var vodBadgeView: TextView
    private lateinit var vodSeekBar: SeekBar
    private lateinit var vodTimeElapsedView: TextView
    private lateinit var vodTimeTotalView: TextView
    private lateinit var vodPlayPauseBtn: Button
    private lateinit var vodSpeedBtn: Button
    private lateinit var vodResolutionBtn: Button
    private lateinit var vodFullscreenBtn: Button

    // Library, TV Guide, Shares, Plugins, Clamped Settings containers
    private lateinit var libraryPane: LinearLayout
    private lateinit var libraryFilterRow: LinearLayout
    private lateinit var librarySearchBox: EditText
    private lateinit var libraryItemsContainer: LinearLayout
    private lateinit var tvGuidePane: LinearLayout
    private lateinit var tvGuideListContainer: LinearLayout
    private lateinit var sharesPane: LinearLayout
    private lateinit var sharesListContainer: LinearLayout
    private lateinit var pluginsPane: LinearLayout
    private lateinit var pluginsListContainer: LinearLayout
    private lateinit var settingsScrollHost: ScrollView
    private lateinit var settingsClampedColumn: LinearLayout

    // Overlays
    private lateinit var statsCardView: TextView
    private lateinit var subtitleTextView: TextView
    private lateinit var numericZapBadge: TextView
    private lateinit var exitFullscreenBadge: Button
    private lateinit var showControlsFab: Button
    private val navTabButtons = LinkedHashMap<WorkspaceTab, Button>()
    private val portraitTabButtons = LinkedHashMap<WorkspaceTab, Button>()
    private var headerFullscreenButton: Button? = null
    private var liveResolutionButton: Button? = null

    private val springInterpolator = OvershootInterpolator(1.08f)
    private val numericBuffer = StringBuilder()
    private val mainHandler = Handler(Looper.getMainLooper())

    private val commitNumericZapRunnable = Runnable {
        val num = numericBuffer.toString().toIntOrNull()
        numericBuffer.clear()
        numericZapBadge.visibility = View.GONE
        if (num != null && num in 1..channels.size) {
            playChannel(channels[num - 1], hideWorkspaceOnSelect = isTelevision)
        }
    }

    private val mcpPollRunnable = object : Runnable {
        override fun run() {
            if (!catalog.isMcpRunning) return
            drainMcpCommands()
            pushMcpStatus()
            mainHandler.postDelayed(this, 250L)
        }
    }

    private val pickLocalM3uLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) {
            runCatching {
                val headBytes = ByteArray(64)
                val headRead = contentResolver.openInputStream(uri)?.use { it.read(headBytes) } ?: 0
                val headStr = if (headRead > 0) String(headBytes, 0, headRead, Charsets.UTF_8) else ""
                if (headStr.trimStart().startsWith("#EXTM3U", ignoreCase = true)) {
                    val rawBytes = contentResolver.openInputStream(uri)?.use { stream ->
                        CatalogRepository.readBoundedResponse(stream, maxBytes = 16 * 1024 * 1024)
                    } ?: ByteArray(0)
                    val raw = String(rawBytes, Charsets.UTF_8)
                    catalog.importPlaylistText(name = "Local M3U/M3U8", rawText = raw)
                    reloadCatalogAndUi()
                    Toast.makeText(this, "Imported M3U/M3U8 playlist", Toast.LENGTH_SHORT).show()
                } else {
                    val title = uri.lastPathSegment?.substringAfterLast('/')?.ifBlank { "Local Media" } ?: "Local Media"
                    catalog.importLocalMediaPath(uri.toString(), title)
                    refreshLibraryPane()
                    switchWorkspaceTab(WorkspaceTab.VIDEO)
                    player.playVodStream(title, uri.toString())
                }
            }.onFailure {
                Toast.makeText(this, "Open failed: ${it.message}", Toast.LENGTH_LONG).show()
            }
        }
    }

    private val pickLocalVodFileLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) {
            val uriStr = uri.toString()
            val title = uri.lastPathSegment?.substringAfterLast('/')?.ifBlank { "Local Video" } ?: "Local Video"
            val itemObj = runCatching { catalog.importLocalMediaPath(uriStr, title) }.getOrNull()
            val itemId = itemObj?.optLong("id")?.takeIf { it > 0L }
            refreshLibraryPane()
            openVideoInDedicatedTab(title = title, url = uriStr, mediaItemId = itemId, startPosMs = 0L)
        }
    }

    private val exportBackupLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/json")
    ) { uri ->
        if (uri != null) {
            runCatching {
                val json = catalog.exportBackupJson()
                contentResolver.openOutputStream(uri)?.use { it.write(json.toByteArray(Charsets.UTF_8)) }
                Toast.makeText(this, "Backup saved!", Toast.LENGTH_SHORT).show()
            }.onFailure {
                Toast.makeText(this, "Backup failed: ${it.message}", Toast.LENGTH_LONG).show()
            }
        }
    }

    private val restoreBackupLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri != null) {
            runCatching {
                val raw = contentResolver.openInputStream(uri)?.use { String(it.readBytes(), Charsets.UTF_8) } ?: ""
                val sum = catalog.importBackupJson(raw, merge = true)
                Toast.makeText(
                    this,
                    "Restored ${sum.optInt("mediaItemsRestored")} items & ${sum.optInt("sharesRestored")} shares",
                    Toast.LENGTH_LONG
                ).show()
                applyPersistedSettingsToRuntime()
                rebuildThemeIfInitialized()
                reloadCatalogAndUi()
            }.onFailure {
                Toast.makeText(this, "Restore failed: ${it.message}", Toast.LENGTH_LONG).show()
            }
        }
    }

    private fun resolveExpressivePalette(mode: String): M3ExpressivePalette {
        val effMode = if (mode.equals("system", ignoreCase = true)) {
            val nightBits = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
            if (nightBits == Configuration.UI_MODE_NIGHT_NO) "material_you_light" else "material_you_dark"
        } else {
            mode.lowercase(Locale.US)
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            (effMode == "material_you_dark" || effMode == "material_you_light" || effMode == "material_you")
        ) {
            val isLight = effMode == "material_you_light"
            return if (isLight) {
                M3ExpressivePalette(
                    surface = ContextCompat.getColor(this, android.R.color.system_neutral1_50),
                    surfaceContainerLowest = Color.WHITE,
                    surfaceContainerLow = ContextCompat.getColor(this, android.R.color.system_neutral1_100),
                    surfaceContainer = ContextCompat.getColor(this, android.R.color.system_neutral2_100),
                    surfaceContainerHigh = ContextCompat.getColor(this, android.R.color.system_neutral2_200),
                    surfaceContainerHighest = ContextCompat.getColor(this, android.R.color.system_neutral2_300),
                    primary = ContextCompat.getColor(this, android.R.color.system_accent1_600),
                    onPrimary = Color.WHITE,
                    primaryContainer = ContextCompat.getColor(this, android.R.color.system_accent1_100),
                    onPrimaryContainer = ContextCompat.getColor(this, android.R.color.system_accent1_900),
                    secondaryContainer = ContextCompat.getColor(this, android.R.color.system_accent2_100),
                    onSecondaryContainer = ContextCompat.getColor(this, android.R.color.system_accent2_900),
                    tertiaryContainer = ContextCompat.getColor(this, android.R.color.system_accent3_100),
                    onTertiaryContainer = ContextCompat.getColor(this, android.R.color.system_accent3_900),
                    errorContainer = Color.parseColor("#FFDAD6"),
                    onErrorContainer = Color.parseColor("#410002"),
                    onSurface = ContextCompat.getColor(this, android.R.color.system_neutral1_900),
                    onSurfaceVariant = ContextCompat.getColor(this, android.R.color.system_neutral2_700),
                    outlineVariant = ContextCompat.getColor(this, android.R.color.system_neutral2_300),
                    statsSurface = Color.parseColor("#E6111520"),
                    statsAccent = Color.parseColor("#A6F4C5")
                )
            } else {
                M3ExpressivePalette(
                    surface = Color.argb(226, 14, 18, 26),
                    surfaceContainerLowest = Color.argb(235, 9, 12, 18),
                    surfaceContainerLow = ContextCompat.getColor(this, android.R.color.system_neutral1_900),
                    surfaceContainer = ContextCompat.getColor(this, android.R.color.system_neutral2_800),
                    surfaceContainerHigh = ContextCompat.getColor(this, android.R.color.system_neutral2_700),
                    surfaceContainerHighest = ContextCompat.getColor(this, android.R.color.system_neutral2_600),
                    primary = ContextCompat.getColor(this, android.R.color.system_accent1_200),
                    onPrimary = ContextCompat.getColor(this, android.R.color.system_accent1_800),
                    primaryContainer = ContextCompat.getColor(this, android.R.color.system_accent1_700),
                    onPrimaryContainer = ContextCompat.getColor(this, android.R.color.system_accent1_100),
                    secondaryContainer = ContextCompat.getColor(this, android.R.color.system_accent2_700),
                    onSecondaryContainer = ContextCompat.getColor(this, android.R.color.system_accent2_100),
                    tertiaryContainer = ContextCompat.getColor(this, android.R.color.system_accent3_700),
                    onTertiaryContainer = ContextCompat.getColor(this, android.R.color.system_accent3_100),
                    errorContainer = Color.parseColor("#93000A"),
                    onErrorContainer = Color.parseColor("#FFDAD6"),
                    onSurface = ContextCompat.getColor(this, android.R.color.system_neutral1_50),
                    onSurfaceVariant = ContextCompat.getColor(this, android.R.color.system_neutral2_200),
                    outlineVariant = ContextCompat.getColor(this, android.R.color.system_neutral2_600),
                    statsSurface = Color.parseColor("#DD0D131F"),
                    statsAccent = Color.parseColor("#86EFAC")
                )
            }
        }

        return when (effMode) {
            "amoled_black" -> M3ExpressivePalette(
                surface = Color.parseColor("#E6000000"),
                surfaceContainerLowest = Color.parseColor("#F2000000"),
                surfaceContainerLow = Color.parseColor("#EB07080C"),
                surfaceContainer = Color.parseColor("#EB0E1017"),
                surfaceContainerHigh = Color.parseColor("#F0171A24"),
                surfaceContainerHighest = Color.parseColor("#F5222634"),
                primary = Color.parseColor("#A8C7FA"),
                onPrimary = Color.parseColor("#062E6F"),
                primaryContainer = Color.parseColor("#0842A0"),
                onPrimaryContainer = Color.parseColor("#D3E3FD"),
                secondaryContainer = Color.parseColor("#1E2A3B"),
                onSecondaryContainer = Color.parseColor("#D6E3FF"),
                tertiaryContainer = Color.parseColor("#3B224A"),
                onTertiaryContainer = Color.parseColor("#F5D9FF"),
                errorContainer = Color.parseColor("#7F1D1D"),
                onErrorContainer = Color.parseColor("#FECACA"),
                onSurface = Color.parseColor("#F8FAFC"),
                onSurfaceVariant = Color.parseColor("#94A3B8"),
                outlineVariant = Color.parseColor("#272B38"),
                statsSurface = Color.parseColor("#E6050608"),
                statsAccent = Color.parseColor("#FBBF24")
            )
            "light", "material_you_light" -> M3ExpressivePalette(
                surface = Color.parseColor("#EEF4F6FB"),
                surfaceContainerLowest = Color.parseColor("#F8FFFFFF"),
                surfaceContainerLow = Color.parseColor("#F2EEF2F9"),
                surfaceContainer = Color.parseColor("#F4E5ECF6"),
                surfaceContainerHigh = Color.parseColor("#F7DAE3F1"),
                surfaceContainerHighest = Color.parseColor("#FAD0DBEC"),
                primary = Color.parseColor("#0B57D0"),
                onPrimary = Color.WHITE,
                primaryContainer = Color.parseColor("#D3E3FD"),
                onPrimaryContainer = Color.parseColor("#041E49"),
                secondaryContainer = Color.parseColor("#DCE4F5"),
                onSecondaryContainer = Color.parseColor("#131C2B"),
                tertiaryContainer = Color.parseColor("#F3DAFF"),
                onTertiaryContainer = Color.parseColor("#2C0E3D"),
                errorContainer = Color.parseColor("#FFDAD6"),
                onErrorContainer = Color.parseColor("#410002"),
                onSurface = Color.parseColor("#0F172A"),
                onSurfaceVariant = Color.parseColor("#475569"),
                outlineVariant = Color.parseColor("#CBD5E1"),
                statsSurface = Color.parseColor("#E6111827"),
                statsAccent = Color.parseColor("#86EFAC")
            )
            else -> M3ExpressivePalette(
                surface = Color.parseColor("#DE0E131F"),
                surfaceContainerLowest = Color.parseColor("#E8090D16"),
                surfaceContainerLow = Color.parseColor("#E5131929"),
                surfaceContainer = Color.parseColor("#EB182033"),
                surfaceContainerHigh = Color.parseColor("#F0202A42"),
                surfaceContainerHighest = Color.parseColor("#F52A3652"),
                primary = Color.parseColor("#ADC6FF"),
                onPrimary = Color.parseColor("#002E69"),
                primaryContainer = Color.parseColor("#1B438F"),
                onPrimaryContainer = Color.parseColor("#D8E2FF"),
                secondaryContainer = Color.parseColor("#28344E"),
                onSecondaryContainer = Color.parseColor("#DAE2F9"),
                tertiaryContainer = Color.parseColor("#482A5A"),
                onTertiaryContainer = Color.parseColor("#F7D8FF"),
                errorContainer = Color.parseColor("#7F1D1D"),
                onErrorContainer = Color.parseColor("#FFDAD6"),
                onSurface = Color.parseColor("#EEF2FF"),
                onSurfaceVariant = Color.parseColor("#B4C0D8"),
                outlineVariant = Color.parseColor("#34405A"),
                statsSurface = Color.parseColor("#E00B101C"),
                statsAccent = Color.parseColor("#86EFAC")
            )
        }
    }

    private fun persistSettingsPatch(vararg pairs: Pair<String, Any?>) {
        val patch = JSONObject()
        for ((k, v) in pairs) {
            patch.put(k, v ?: JSONObject.NULL)
        }
        runCatching { catalog.updateSettings(patch.toString()) }
    }

    private fun engineModeFromPreference(pref: String): HybridAndroidPlayer.EngineMode =
        when (pref.trim().lowercase(Locale.US)) {
            "rust", "force_rust" -> HybridAndroidPlayer.EngineMode.FORCE_RUST
            "native_fallback", "exoplayer", "mpv" -> HybridAndroidPlayer.EngineMode.FORCE_EXOPLAYER
            else -> HybridAndroidPlayer.EngineMode.AUTO_HYBRID
        }

    private fun applyPersistedSettingsToRuntime() {
        val settings = runCatching { catalog.getSettings() }.getOrNull() ?: return
        val rawSettings = runCatching { catalog.getRawSettingsJson() }.getOrNull()
        showStatsPane = settings.showDiagnosticsHud
        sidebarWidthDp = settings.sidebarWidth.coerceIn(160, 420)
        themeMode = rawSettings?.optString("themeMode", "dark_cinema")?.ifBlank { "dark_cinema" } ?: "dark_cinema"
        palette = resolveExpressivePalette(themeMode)

        subtitleScale = settings.subtitleScale.coerceIn(0.6f, 2.2f)
        subtitleBgOpacity = settings.subtitleBgOpacity.coerceIn(0.15f, 0.95f)
        subtitleColor = rawSettings?.optString("subtitleColor", "#FFFFFF")?.ifBlank { "#FFFFFF" } ?: "#FFFFFF"
        subtitleStyle = rawSettings?.optString("subtitleStyle", "boxed")?.ifBlank { "boxed" } ?: "boxed"
        subtitleFontFamily = rawSettings?.optString("subtitleFontFamily", "system")?.ifBlank { "system" } ?: "system"
        subtitleBold = rawSettings?.optBoolean("subtitleBold", true) ?: true
        subtitlePosition = rawSettings?.optString("subtitlePosition", "bottom")?.ifBlank { "bottom" } ?: "bottom"

        player.volumeLevel = settings.defaultVolume
        player.engineMode = engineModeFromPreference(
            rawSettings?.optString("enginePreference", "auto") ?: "auto"
        )
        player.hdrPreference = settings.hdrPreference
        player.decodeMode = settings.decodeMode
        player.hlsMaxHeight = settings.hlsMaxHeight.coerceAtLeast(0)
        player.audioOutputMode = rawSettings?.optString("audioOutputMode", "auto") ?: "auto"
        player.backgroundPlayOffscreen = settings.backgroundPlayOffscreen
        player.subtitlesEnabled = settings.subtitlesEnabled
        player.subtitleDelayMs = settings.subtitleDelayMs
        player.ipStackMode = settings.ipStackMode
        player.smartRoutingEnabled = settings.smartRoutingEnabled
        player.proxyMode = settings.proxyMode
        player.proxyUrl = settings.proxyUrl
        mcpConfiguredPort = settings.mcpPort
        mcpAllowLan = settings.mcpAllowLan

        if (::subtitleTextView.isInitialized) {
            applySubtitleOverlayStyle()
        }
        if (::statsCardView.isInitialized) {
            renderStatisticsAndVodUi(player.stats, null)
        }
    }

    private fun maskSecretToken(token: String): String {
        val t = token.trim()
        if (t.isEmpty()) return "(auto-generated on start)"
        if (t.length <= 8) return "••••••••"
        return "${t.take(4)}••••••••${t.takeLast(4)}"
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val uiModeMgr = getSystemService(Context.UI_MODE_SERVICE) as? UiModeManager
        isTelevision = uiModeMgr?.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION

        catalog = CatalogRepository(this)
        palette = resolveExpressivePalette("dark_cinema")
        player = HybridAndroidPlayer(this).apply {
            catalogRef = catalog
            onStateChanged = { stats, errMsg ->
                renderStatisticsAndVodUi(stats, errMsg)
            }
        }

        val settings = runCatching { catalog.getSettings() }.getOrNull()
        applyPersistedSettingsToRuntime()

        setContentView(buildRootLayout())
        reloadCatalogAndUi()

        if (settings?.mcpEnabled == true) {
            setMcpServerEnabled(true, persist = false)
        }
    }

    override fun onStop() {
        super.onStop()
        val inPip = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode
        if (!isChangingConfigurations && !inPip && !player.backgroundPlayOffscreen && player.isPlaying) {
            pausedForBackground = true
            player.setPlaying(false)
        }
    }

    override fun onStart() {
        super.onStart()
        if (pausedForBackground) {
            pausedForBackground = false
            player.setPlaying(true)
        }
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(mcpPollRunnable)
        mainHandler.removeCallbacks(commitNumericZapRunnable)
        uiScope.cancel()
        lanServer?.stop()
        player.release()
        catalog.close()
        super.onDestroy()
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (!isTelevision && !player.backgroundPlayOffscreen && player.isPlaying && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            enterPip()
        }
    }

    private fun enterPip() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val params = PictureInPictureParams.Builder()
                .setAspectRatio(Rational(16, 9))
                .build()
            enterPictureInPictureMode(params)
        }
    }

    // MARK: - 10-Foot Android TV Remote & Media Key Dispatch

    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        if (keyCode in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 &&
            activeTab == WorkspaceTab.LIVE_TV &&
            (!isWorkspaceVisible || (!channelListView.hasFocus() && !isEditingText()))
        ) {
            val digit = keyCode - KeyEvent.KEYCODE_0
            numericBuffer.append(digit)
            numericZapBadge.text = "CH $numericBuffer"
            numericZapBadge.visibility = View.VISIBLE
            mainHandler.removeCallbacks(commitNumericZapRunnable)
            mainHandler.postDelayed(commitNumericZapRunnable, 1_100L)
            return true
        }

        when (keyCode) {
            KeyEvent.KEYCODE_CHANNEL_UP -> {
                zapRelative(-1)
                return true
            }
            KeyEvent.KEYCODE_CHANNEL_DOWN -> {
                zapRelative(1)
                return true
            }
            KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, KeyEvent.KEYCODE_MEDIA_PLAY, KeyEvent.KEYCODE_MEDIA_PAUSE -> {
                player.togglePlayPause()
                syncVodTransportButtons()
                return true
            }
            KeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> {
                if (player.isVodSession) {
                    player.seekRelative(10_000L)
                    return true
                }
            }
            KeyEvent.KEYCODE_MEDIA_REWIND -> {
                if (player.isVodSession) {
                    player.seekRelative(-10_000L)
                    return true
                }
            }
            KeyEvent.KEYCODE_CAPTIONS -> {
                player.setSubtitlesActive(!player.subtitlesEnabled)
                Toast.makeText(
                    this,
                    if (player.subtitlesEnabled) "Subtitles Enabled" else "Subtitles Off",
                    Toast.LENGTH_SHORT
                ).show()
                return true
            }
            KeyEvent.KEYCODE_MENU, KeyEvent.KEYCODE_GUIDE, KeyEvent.KEYCODE_INFO -> {
                toggleWorkspaceVisibility()
                return true
            }
            KeyEvent.KEYCODE_DPAD_UP -> {
                if (!isWorkspaceVisible && !player.isVodSession) {
                    zapRelative(-1)
                    return true
                }
            }
            KeyEvent.KEYCODE_DPAD_DOWN -> {
                if (!isWorkspaceVisible && !player.isVodSession) {
                    zapRelative(1)
                    return true
                }
            }
            KeyEvent.KEYCODE_DPAD_LEFT -> {
                if ((!isWorkspaceVisible || activeTab == WorkspaceTab.VIDEO) && player.isVodSession && !isEditingText()) {
                    player.seekRelative(-10_000L)
                    return true
                }
            }
            KeyEvent.KEYCODE_DPAD_RIGHT -> {
                if ((!isWorkspaceVisible || activeTab == WorkspaceTab.VIDEO) && player.isVodSession && !isEditingText()) {
                    player.seekRelative(10_000L)
                    return true
                }
            }
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER -> {
                if (!isWorkspaceVisible) {
                    toggleWorkspaceVisibility()
                    return true
                }
            }
            KeyEvent.KEYCODE_BACK -> {
                if (isFullscreen) {
                    setFullscreenMode(false)
                    return true
                }
                if (isWorkspaceVisible && (player.currentChannel != null || player.isVodSession)) {
                    toggleWorkspaceVisibility()
                    return true
                }
            }
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        applyAdaptiveNavigationLayout(newConfig)
        if (::rootContainer.isInitialized) {
            rootContainer.post { updateVideoSurfaceAspectRatio(lastVideoWidth, lastVideoHeight) }
        }
    }

    private fun isEditingText(): Boolean = currentFocus is EditText

    private fun isWideNavigation(config: Configuration = resources.configuration): Boolean =
        isTelevision || config.orientation == Configuration.ORIENTATION_LANDSCAPE || config.screenWidthDp >= 600

    private fun applyAdaptiveNavigationLayout(config: Configuration) {
        if (!::workspaceShell.isInitialized) return
        val wide = isWideNavigation(config)
        navRailContainer.visibility = if (wide) View.VISIBLE else View.GONE
        railSplitterHandle.visibility = if (wide && !isTelevision) View.VISIBLE else View.GONE
        topPortraitNavScroll.visibility = if (wide) View.GONE else View.VISIBLE
        if (wide) {
            val clampedDp = sidebarWidthDp.coerceIn(160, 420)
            navRailContainer.layoutParams = LinearLayout.LayoutParams(dp(clampedDp), MATCH_PARENT)
        }
    }

    private fun toggleWorkspaceVisibility() {
        isWorkspaceVisible = !isWorkspaceVisible
        workspaceShell.visibility = if (isWorkspaceVisible) View.VISIBLE else View.GONE
        syncFullscreenButtons()
        if (isWorkspaceVisible) {
            workspaceShell.alpha = 0.86f
            workspaceShell.animate().alpha(1f).setDuration(180L).start()
            if (activeTab == WorkspaceTab.LIVE_TV) {
                channelListView.requestFocus()
            }
        }
    }

    // Explicit Full Screen / Exit Full Screen only (decoupled from OS multi-window resize events)
    @Suppress("DEPRECATION")
    private fun setFullscreenMode(enable: Boolean) {
        isFullscreen = enable
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val ctrl = window.insetsController
            if (enable) {
                ctrl?.hide(WindowInsets.Type.statusBars() or WindowInsets.Type.navigationBars())
                ctrl?.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            } else {
                ctrl?.show(WindowInsets.Type.statusBars() or WindowInsets.Type.navigationBars())
            }
        } else {
            window.decorView.systemUiVisibility = if (enable) {
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY or
                    View.SYSTEM_UI_FLAG_FULLSCREEN or
                    View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or
                    View.SYSTEM_UI_FLAG_LAYOUT_STABLE or
                    View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION or
                    View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
            } else {
                View.SYSTEM_UI_FLAG_VISIBLE
            }
        }
        isWorkspaceVisible = !enable
        if (::workspaceShell.isInitialized) {
            workspaceShell.visibility = if (isWorkspaceVisible) View.VISIBLE else View.GONE
        }
        syncFullscreenButtons()
        if (::rootContainer.isInitialized) {
            rootContainer.post { updateVideoSurfaceAspectRatio(lastVideoWidth, lastVideoHeight) }
        }
    }

    private val hudAutoHideRunnable = Runnable {
        if (!player.isPlaying) return@Runnable
        if (::exitFullscreenBadge.isInitialized && exitFullscreenBadge.visibility == View.VISIBLE) {
            exitFullscreenBadge.animate().alpha(0f).setDuration(320L).withEndAction {
                exitFullscreenBadge.visibility = View.GONE
                exitFullscreenBadge.alpha = 1f
            }.start()
        }
        if (::showControlsFab.isInitialized && showControlsFab.visibility == View.VISIBLE) {
            showControlsFab.animate().alpha(0f).setDuration(320L).withEndAction {
                showControlsFab.visibility = View.GONE
                showControlsFab.alpha = 1f
            }.start()
        }
    }

    private fun schedulePlayerChromeAutoHide() {
        mainHandler.removeCallbacks(hudAutoHideRunnable)
        if ((isFullscreen || !isWorkspaceVisible) && player.isPlaying) {
            mainHandler.postDelayed(hudAutoHideRunnable, 3_000L)
        }
    }

    private fun syncFullscreenButtons() {
        val fsLabel = if (isFullscreen) "Exit Full Screen" else "Full Screen"
        headerFullscreenButton?.text = fsLabel
        if (::vodFullscreenBtn.isInitialized) {
            vodFullscreenBtn.text = fsLabel
        }
        if (::exitFullscreenBadge.isInitialized) {
            exitFullscreenBadge.animate().cancel()
            exitFullscreenBadge.alpha = 1f
            exitFullscreenBadge.visibility = if (isFullscreen) View.VISIBLE else View.GONE
        }
        if (::showControlsFab.isInitialized) {
            showControlsFab.animate().cancel()
            showControlsFab.alpha = 1f
            showControlsFab.visibility = if (!isWorkspaceVisible && !isFullscreen) View.VISIBLE else View.GONE
        }
        schedulePlayerChromeAutoHide()
    }

    private fun updateVideoSurfaceAspectRatio(videoW: Int, videoH: Int) {
        if (!::rootContainer.isInitialized || !::surfaceView.isInitialized) return
        val containerW = rootContainer.width
        val containerH = rootContainer.height
        if (containerW <= 0 || containerH <= 0) return

        val lp = surfaceView.layoutParams as? FrameLayout.LayoutParams ?: return
        if (videoW <= 0 || videoH <= 0) {
            if (lp.width != MATCH_PARENT || lp.height != MATCH_PARENT) {
                lp.width = MATCH_PARENT
                lp.height = MATCH_PARENT
                lp.gravity = Gravity.CENTER
                surfaceView.layoutParams = lp
            }
            return
        }

        val videoAspect = videoW.toFloat() / videoH.toFloat()
        val containerAspect = containerW.toFloat() / containerH.toFloat()
        val targetW: Int
        val targetH: Int
        if (videoAspect > containerAspect) {
            targetW = containerW
            targetH = (containerW / videoAspect).toInt().coerceAtLeast(1)
        } else {
            targetH = containerH
            targetW = (containerH * videoAspect).toInt().coerceAtLeast(1)
        }
        if (lp.width != targetW || lp.height != targetH || lp.gravity != Gravity.CENTER) {
            lp.width = targetW
            lp.height = targetH
            lp.gravity = Gravity.CENTER
            surfaceView.layoutParams = lp
        }
    }

    // MARK: - Material Design 3 Expressive View Builders

    private fun buildRootLayout(): View {
        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
        }
        rootContainer = root
        root.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if ((right - left) != (oldRight - oldLeft) || (bottom - top) != (oldBottom - oldTop)) {
                updateVideoSurfaceAspectRatio(lastVideoWidth, lastVideoHeight)
            }
        }

        // 1. Hardware Video SurfaceView
        surfaceView = SurfaceView(this).apply {
            holder.addCallback(object : SurfaceHolder.Callback {
                override fun surfaceCreated(holder: SurfaceHolder) {
                    player.attachSurface(holder.surface)
                }

                override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
                    player.attachSurface(holder.surface)
                }

                override fun surfaceDestroyed(holder: SurfaceHolder) {
                    player.attachSurface(null)
                }
            })
        }

        val detector = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onSingleTapConfirmed(e: MotionEvent): Boolean {
                if (isFullscreen) {
                    if (exitFullscreenBadge.visibility == View.VISIBLE && player.isPlaying) {
                        mainHandler.removeCallbacks(hudAutoHideRunnable)
                        exitFullscreenBadge.animate().alpha(0f).setDuration(220L).withEndAction {
                            exitFullscreenBadge.visibility = View.GONE
                            exitFullscreenBadge.alpha = 1f
                        }.start()
                    } else {
                        exitFullscreenBadge.animate().cancel()
                        exitFullscreenBadge.alpha = 0f
                        exitFullscreenBadge.visibility = View.VISIBLE
                        exitFullscreenBadge.animate().alpha(1f).setDuration(180L).start()
                        schedulePlayerChromeAutoHide()
                    }
                } else {
                    toggleWorkspaceVisibility()
                }
                return true
            }

            override fun onDoubleTap(e: MotionEvent): Boolean {
                player.togglePlayPause()
                syncVodTransportButtons()
                return true
            }

            override fun onFling(e1: MotionEvent?, e2: MotionEvent, velocityX: Float, velocityY: Float): Boolean {
                if (!player.isVodSession && abs(velocityY) > abs(velocityX) && abs(velocityY) > 600f) {
                    zapRelative(if (velocityY < 0) 1 else -1)
                    return true
                }
                return false
            }
        })
        surfaceView.setOnTouchListener { _, ev ->
            detector.onTouchEvent(ev)
            true
        }
        root.addView(surfaceView, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT, Gravity.CENTER))

        // 2. Live Broadcast / WebVTT / CEA-608 / Teletext Subtitle Overlay
        subtitleTextView = TextView(this).apply {
            setTextColor(Color.WHITE)
            gravity = Gravity.CENTER
            typeface = Typeface.DEFAULT_BOLD
            setShadowLayer(4f, 0f, 2f, Color.BLACK)
            setPadding(dp(18), dp(8), dp(18), dp(8))
            visibility = View.GONE
        }
        root.addView(
            subtitleTextView,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL).apply {
                setMargins(dp(32), dp(16), dp(32), dp(42))
            }
        )
        applySubtitleOverlayStyle()

        // 3. Compact Line-Wrapping Playback Statistics Card (Top-Right, hugs content, max 316dp width)
        statsCardView = TextView(this).apply {
            setTextColor(palette.statsAccent)
            textSize = 10.5f
            typeface = Typeface.MONOSPACE
            maxWidth = dp(316)
            setLineSpacing(dp(2).toFloat(), 1.04f)
            setPadding(dp(14), dp(10), dp(14), dp(10))
            background = expressiveSurfaceDrawable(palette.statsSurface, palette.outlineVariant, dp(18))
            visibility = View.GONE
        }
        root.addView(
            statsCardView,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.TOP or Gravity.END).apply {
                setMargins(dp(14), dp(14), dp(14), dp(14))
            }
        )

        // 4. Numeric Remote Channel Entry Pill ("CH 12")
        numericZapBadge = TextView(this).apply {
            setTextColor(palette.onPrimaryContainer)
            textSize = 22f
            typeface = Typeface.DEFAULT_BOLD
            setPadding(dp(20), dp(10), dp(20), dp(10))
            background = expressiveSurfaceDrawable(palette.primaryContainer, palette.primary, dp(24))
            visibility = View.GONE
        }
        root.addView(
            numericZapBadge,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.TOP or Gravity.START).apply {
                setMargins(dp(24), dp(64), dp(24), dp(24))
            }
        )

        // 5. Explicit Exit Full Screen Pill & Show Workspace Pill
        exitFullscreenBadge = makeExpressivePillButton("Exit Full Screen", filled = true) {
            setFullscreenMode(false)
        }.apply {
            visibility = View.GONE
        }
        root.addView(
            exitFullscreenBadge,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.TOP or Gravity.START).apply {
                setMargins(dp(16), dp(16), dp(16), dp(16))
            }
        )

        showControlsFab = makeExpressivePillButton("Controls", filled = false) {
            toggleWorkspaceVisibility()
        }.apply {
            visibility = View.GONE
        }
        root.addView(
            showControlsFab,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.BOTTOM or Gravity.START).apply {
                setMargins(dp(16), dp(16), dp(16), dp(16))
            }
        )

        // 6. Material Design 3 Expressive Workspace Shell (Resizable Navigation Rail + 7-Tab Content Host)
        val outerVertical = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }

        // Portrait compact stadium navigation bar
        topPortraitNavRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(12), dp(10), dp(12), dp(6))
            background = expressiveSurfaceDrawable(palette.surfaceContainerLowest, palette.outlineVariant, dp(24))
        }
        for (tab in WorkspaceTab.values()) {
            val btn = makeExpressivePillButton(tab.title, filled = tab == activeTab) {
                switchWorkspaceTab(tab)
            }
            portraitTabButtons[tab] = btn
            topPortraitNavRow.addView(btn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)).apply {
                rightMargin = dp(6)
            })
        }
        topPortraitNavScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(dp(10), dp(10), dp(10), dp(4))
            addView(topPortraitNavRow)
        }
        outerVertical.addView(topPortraitNavScroll, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))

        val horizontalRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(12), dp(10), dp(12), dp(12))
        }

        // Resizable Material 3 Expressive Navigation Rail
        navRailContainer = buildNavigationRail()
        horizontalRow.addView(navRailContainer, LinearLayout.LayoutParams(dp(sidebarWidthDp), MATCH_PARENT))

        // Draggable Resize Handle for Sidebar / Navigation Rail (160dp..420dp)
        railSplitterHandle = View(this).apply {
            background = expressiveSurfaceDrawable(palette.outlineVariant, Color.TRANSPARENT, dp(4))
            alpha = 0.7f
            var dragStartRawX = 0f
            var dragStartWidthDp = sidebarWidthDp
            setOnTouchListener { v, ev ->
                when (ev.actionMasked) {
                    MotionEvent.ACTION_DOWN -> {
                        dragStartRawX = ev.rawX
                        dragStartWidthDp = sidebarWidthDp
                        v.alpha = 1.0f
                        true
                    }
                    MotionEvent.ACTION_MOVE -> {
                        val deltaDp = ((ev.rawX - dragStartRawX) / resources.displayMetrics.density).toInt()
                        sidebarWidthDp = (dragStartWidthDp + deltaDp).coerceIn(160, 420)
                        navRailContainer.layoutParams = LinearLayout.LayoutParams(dp(sidebarWidthDp), MATCH_PARENT)
                        true
                    }
                    MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                        v.alpha = 0.7f
                        persistSettingsPatch("sidebarWidth" to sidebarWidthDp)
                        true
                    }
                    else -> false
                }
            }
        }
        horizontalRow.addView(
            railSplitterHandle,
            LinearLayout.LayoutParams(dp(6), MATCH_PARENT).apply {
                leftMargin = dp(4)
                rightMargin = dp(8)
                topMargin = dp(24)
                bottomMargin = dp(24)
            }
        )

        // Content Host holding all 7 embedded workspaces
        workspaceContentHost = FrameLayout(this)
        liveTvPane = buildLiveTvPane()
        videoTabOverlay = buildVideoTabPane()
        libraryPane = buildLibraryPane()
        tvGuidePane = buildTvGuidePane()
        sharesPane = buildSharesPane()
        pluginsPane = buildPluginsPane()
        settingsScrollHost = buildClampedSettingsPane()

        workspaceContentHost.addView(liveTvPane, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        workspaceContentHost.addView(
            videoTabOverlay,
            FrameLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT, Gravity.BOTTOM)
        )
        workspaceContentHost.addView(libraryPane, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        workspaceContentHost.addView(tvGuidePane, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        workspaceContentHost.addView(sharesPane, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        workspaceContentHost.addView(pluginsPane, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        workspaceContentHost.addView(settingsScrollHost, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))

        horizontalRow.addView(workspaceContentHost, LinearLayout.LayoutParams(0, MATCH_PARENT, 1f))
        outerVertical.addView(horizontalRow, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))

        workspaceShell = outerVertical
        root.addView(workspaceShell, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))

        applyAdaptiveNavigationLayout(resources.configuration)
        switchWorkspaceTab(WorkspaceTab.LIVE_TV, animate = false)
        return root
    }

    private fun buildNavigationRail(): LinearLayout {
        val rail = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(16), dp(14), dp(14))
            background = expressiveSurfaceDrawable(palette.surfaceContainerLow, palette.outlineVariant, dp(28))
        }

        val brandRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val titleView = TextView(this).apply {
            text = if (isTelevision) "Ferrite TV" else "Ferrite"
            textSize = 20f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
        }
        brandRow.addView(titleView, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
        brandRow.addView(makeExpressivePillButton("+ Source", filled = true) { showImportDialog() })
        rail.addView(brandRow, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
            bottomMargin = dp(12)
        })

        // 7 Expressive Stadium Navigation Destinations
        val navScroll = ScrollView(this).apply {
            isVerticalScrollBarEnabled = false
        }
        val navItemsCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        for (tab in WorkspaceTab.values()) {
            val btn = Button(this).apply {
                text = tab.title
                isAllCaps = false
                textSize = 13.5f
                gravity = Gravity.START or Gravity.CENTER_VERTICAL
                setPadding(dp(18), dp(10), dp(18), dp(10))
                setOnClickListener { switchWorkspaceTab(tab) }
            }
            navTabButtons[tab] = btn
            navItemsCol.addView(btn, LinearLayout.LayoutParams(MATCH_PARENT, dp(44)).apply {
                bottomMargin = dp(6)
            })
        }
        navScroll.addView(navItemsCol)
        rail.addView(navScroll, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))

        // Bottom Expressive Utility Strip (Stats, Cast, PiP, Explicit Full Screen)
        val utilRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, 0)
        }
        utilRow.addView(makeExpressivePillButton("Stats", filled = false) {
            showStatsPane = !showStatsPane
            persistSettingsPatch("showDiagnosticsHud" to showStatsPane)
            renderStatisticsAndVodUi(player.stats, null)
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)).apply { rightMargin = dp(6) })

        utilRow.addView(makeExpressivePillButton("Cast", filled = false) {
            showCastDialog()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)).apply { rightMargin = dp(6) })

        if (!isTelevision && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            utilRow.addView(makeExpressivePillButton("PiP", filled = false) {
                enterPip()
            }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)).apply { rightMargin = dp(6) })
        }

        val fsBtn = makeExpressivePillButton(if (isFullscreen) "Exit Full Screen" else "Full Screen", filled = false) {
            setFullscreenMode(!isFullscreen)
        }
        headerFullscreenButton = fsBtn
        utilRow.addView(fsBtn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)))

        rail.addView(
            HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                addView(utilRow)
            },
            LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT)
        )
        return rail
    }

    private fun buildLiveTvPane(): LinearLayout {
        val pane = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
        }

        // Groups Card
        val groupsCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(12), dp(14), dp(12), dp(12))
            background = expressiveSurfaceDrawable(palette.surfaceContainer, palette.outlineVariant, dp(24))
        }
        val grpTitle = TextView(this).apply {
            text = "Groups"
            textSize = 14f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
            setPadding(dp(6), 0, dp(6), dp(8))
        }
        groupsCard.addView(grpTitle)
        groupListView = ListView(this).apply {
            dividerHeight = 0
        }
        groupsCard.addView(groupListView, LinearLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        pane.addView(groupsCard, LinearLayout.LayoutParams(dp(190), MATCH_PARENT).apply {
            rightMargin = dp(10)
        })

        // Channels & M3U8 Filter Chips Card
        val channelsCard = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(14), dp(14), dp(14))
            background = expressiveSurfaceDrawable(palette.surfaceContainer, palette.outlineVariant, dp(24))
        }

        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        liveSearchBox = EditText(this).apply {
            hint = "Search Live TV channels & groups…"
            setHintTextColor(palette.onSurfaceVariant)
            setTextColor(palette.onSurface)
            textSize = 14f
            setSingleLine(true)
            setPadding(dp(14), dp(8), dp(14), dp(8))
            background = expressiveSurfaceDrawable(palette.surfaceContainerHigh, palette.outlineVariant, dp(20))
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                    searchQuery = s?.toString()?.trim() ?: ""
                    reloadChannelsOnly()
                }
                override fun afterTextChanged(s: Editable?) {}
            })
        }
        topBar.addView(liveSearchBox, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply {
            rightMargin = dp(8)
        })

        val resBtn = makeExpressivePillButton(formatResolutionLabel(player.hlsMaxHeight), filled = false) {
            showHlsResolutionPickerDialog()
        }
        liveResolutionButton = resBtn
        topBar.addView(resBtn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)).apply { rightMargin = dp(6) })
        topBar.addView(makeExpressivePillButton("EPG", filled = false) {
            showEpgScheduleDialog()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)).apply { rightMargin = dp(6) })
        topBar.addView(makeExpressivePillButton("Hide", filled = false) {
            toggleWorkspaceVisibility()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)))
        channelsCard.addView(topBar, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
            bottomMargin = dp(8)
        })

        // M3U8 / Protocol Filter Chips (`All`, `M3U8`, `TS`, `UDP`, `Catch-up`)
        liveFilterRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
        }
        rebuildLiveProtocolFilterChips()
        channelsCard.addView(
            HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                addView(liveFilterRow)
            },
            LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(8) }
        )

        channelListView = ListView(this).apply {
            isFocusable = true
            dividerHeight = dp(2)
            setOnItemClickListener { _, _, position, _ ->
                channels.getOrNull(position)?.let { ch ->
                    playChannel(ch, hideWorkspaceOnSelect = isTelevision)
                }
            }
            setOnItemLongClickListener { _, _, position, _ ->
                val ch = channels.getOrNull(position) ?: return@setOnItemLongClickListener false
                val actions = arrayOf(
                    "Copy Stream Link",
                    if (ch.isFavorite) "Remove from Favorites" else "Add to Favorites",
                    "Play Channel"
                )
                AlertDialog.Builder(this@MainActivity)
                    .setTitle(ch.name)
                    .setItems(actions) { _, which ->
                        when (which) {
                            0 -> {
                                val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? android.content.ClipboardManager
                                cm?.setPrimaryClip(android.content.ClipData.newPlainText("Ferrite Stream URL", ch.activeUrl))
                                Toast.makeText(this@MainActivity, "Copied stream link", Toast.LENGTH_SHORT).show()
                            }
                            1 -> {
                                val nextFav = !ch.isFavorite
                                catalog.setFavorite(ch.id, nextFav)
                                ch.isFavorite = nextFav
                                Toast.makeText(
                                    this@MainActivity,
                                    if (nextFav) "Added ${ch.name} to Favorites" else "Removed ${ch.name} from Favorites",
                                    Toast.LENGTH_SHORT
                                ).show()
                                reloadChannelsOnly()
                            }
                            2 -> playChannel(ch, hideWorkspaceOnSelect = isTelevision)
                        }
                    }
                    .show()
                true
            }
        }
        channelsCard.addView(channelListView, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        pane.addView(channelsCard, LinearLayout.LayoutParams(0, MATCH_PARENT, 1f))
        return pane
    }

    private fun rebuildLiveProtocolFilterChips() {
        if (!::liveFilterRow.isInitialized) return
        liveFilterRow.removeAllViews()
        val chips = listOf(
            "all" to "All",
            "m3u8" to "M3U8 / HLS",
            "ts" to "MPEG-TS",
            "udp" to "UDP / RTP",
            "catchup" to "Catch-up"
        )
        for ((code, label) in chips) {
            val selected = liveStreamProtocolFilter == code
            val chip = makeExpressivePillButton(label, filled = selected) {
                liveStreamProtocolFilter = code
                rebuildLiveProtocolFilterChips()
                reloadChannelsOnly()
            }
            liveFilterRow.addView(chip, LinearLayout.LayoutParams(WRAP_CONTENT, dp(34)).apply {
                rightMargin = dp(6)
            })
        }
    }

    private fun buildVideoTabPane(): LinearLayout {
        val card = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(14), dp(18), dp(16))
            background = expressiveSurfaceDrawable(palette.surfaceContainerLow, palette.outlineVariant, dp(28))
        }

        // Header Row: Media Title + Format Badge + Open File
        val headerRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        vodTitleView = TextView(this).apply {
            text = "No Video Loaded — Select from Library or Open File / M3U8"
            textSize = 15.5f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }
        headerRow.addView(vodTitleView, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply {
            rightMargin = dp(8)
        })

        vodBadgeView = TextView(this).apply {
            text = "VOD"
            textSize = 11f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSecondaryContainer)
            setPadding(dp(10), dp(4), dp(10), dp(4))
            background = expressiveSurfaceDrawable(palette.secondaryContainer, Color.TRANSPARENT, dp(999))
        }
        headerRow.addView(vodBadgeView, LinearLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT).apply {
            rightMargin = dp(8)
        })

        headerRow.addView(makeExpressivePillButton("Open File / M3U8", filled = false) {
            pickLocalVodFileLauncher.launch(
                arrayOf(
                    "video/*",
                    "application/vnd.apple.mpegurl",
                    "application/x-mpegurl",
                    "audio/x-mpegurl",
                    "*/*"
                )
            )
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)))
        card.addView(headerRow, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
            bottomMargin = dp(10)
        })

        // Timeline Seek Scrubber Row
        val timelineRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        vodTimeElapsedView = TextView(this).apply {
            text = "00:00"
            textSize = 12f
            typeface = Typeface.MONOSPACE
            setTextColor(palette.onSurfaceVariant)
        }
        vodSeekBar = SeekBar(this).apply {
            max = 1000
            progress = 0
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(seekBar: SeekBar?, progress: Int, fromUser: Boolean) {
                    if (fromUser) {
                        val dur = player.stats.durationMs
                        if (dur > 0L) {
                            val previewMs = (dur * progress) / 1000L
                            vodTimeElapsedView.text = formatDurationMs(previewMs)
                        }
                    }
                }

                override fun onStartTrackingTouch(seekBar: SeekBar?) {
                    isScrubbingVod = true
                }

                override fun onStopTrackingTouch(seekBar: SeekBar?) {
                    val dur = player.stats.durationMs
                    if (dur > 0L && seekBar != null) {
                        val targetMs = (dur * seekBar.progress) / 1000L
                        player.seekTo(targetMs)
                    }
                    isScrubbingVod = false
                }
            })
        }
        vodTimeTotalView = TextView(this).apply {
            text = "00:00"
            textSize = 12f
            typeface = Typeface.MONOSPACE
            setTextColor(palette.onSurfaceVariant)
        }
        timelineRow.addView(vodTimeElapsedView, LinearLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT))
        timelineRow.addView(vodSeekBar, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply {
            leftMargin = dp(8)
            rightMargin = dp(8)
        })
        timelineRow.addView(vodTimeTotalView, LinearLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT))
        card.addView(timelineRow, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
            bottomMargin = dp(10)
        })

        // VOD Transport Controls Row (`-10s`, `Play/Pause`, `+10s`, `Stop`, `Speed`, `Res: Auto`, `A/V & Sub`, `Full Screen`)
        val controlsRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }

        controlsRow.addView(makeExpressivePillButton("-10s", filled = false) {
            player.seekRelative(-10_000L)
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(6) })

        vodPlayPauseBtn = makeExpressivePillButton("Play", filled = true) {
            player.togglePlayPause()
            syncVodTransportButtons()
        }
        controlsRow.addView(vodPlayPauseBtn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(6) })

        controlsRow.addView(makeExpressivePillButton("+10s", filled = false) {
            player.seekRelative(10_000L)
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(6) })

        controlsRow.addView(makeExpressivePillButton("Stop", filled = false) {
            player.stop()
            syncVodTransportButtons()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(10) })

        vodSpeedBtn = makeExpressivePillButton(String.format(Locale.US, "%.2gx", player.playbackSpeed), filled = false) {
            val speeds = listOf(0.5f, 0.75f, 1.0f, 1.25f, 1.5f, 2.0f)
            val idx = speeds.indexOfFirst { abs(it - player.playbackSpeed) < 0.05f }
            val next = speeds[(idx + 1) % speeds.size]
            player.updatePlaybackSpeed(next)
            syncVodTransportButtons()
        }
        controlsRow.addView(vodSpeedBtn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(6) })

        vodResolutionBtn = makeExpressivePillButton(formatResolutionLabel(player.hlsMaxHeight), filled = false) {
            showHlsResolutionPickerDialog()
        }
        controlsRow.addView(vodResolutionBtn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(6) })

        controlsRow.addView(makeExpressivePillButton("A/V & Sub", filled = false) {
            showAudioHdrSubtitleDialog()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(6) })

        controlsRow.addView(makeExpressivePillButton("Hide Bar", filled = false) {
            toggleWorkspaceVisibility()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)).apply { rightMargin = dp(6) })

        vodFullscreenBtn = makeExpressivePillButton(
            if (isFullscreen) "Exit Full Screen" else "Full Screen",
            filled = false
        ) {
            setFullscreenMode(!isFullscreen)
        }
        controlsRow.addView(vodFullscreenBtn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(40)))

        card.addView(
            HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                addView(controlsRow)
            },
            LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT)
        )
        return card
    }

    private fun buildLibraryPane(): LinearLayout {
        val pane = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(16), dp(16), dp(16))
            background = expressiveSurfaceDrawable(palette.surfaceContainer, palette.outlineVariant, dp(28))
        }

        val headerRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val title = TextView(this).apply {
            text = "Media Library"
            textSize = 18f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
        }
        headerRow.addView(title, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
        headerRow.addView(makeExpressivePillButton("+ Add URL / M3U8", filled = true) {
            showAddLibraryUrlDialog()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)).apply { rightMargin = dp(6) })
        headerRow.addView(makeExpressivePillButton("Open File", filled = false) {
            pickLocalVodFileLauncher.launch(
                arrayOf(
                    "video/*",
                    "application/vnd.apple.mpegurl",
                    "application/x-mpegurl",
                    "audio/x-mpegurl",
                    "*/*"
                )
            )
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)).apply { rightMargin = dp(6) })
        headerRow.addView(makeDestructivePillButton("Clear All") {
            confirmClearLibraryDialog()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)))
        pane.addView(headerRow, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
            bottomMargin = dp(10)
        })

        librarySearchBox = EditText(this).apply {
            hint = "Search movies, episodes, & M3U8 VOD streams…"
            setHintTextColor(palette.onSurfaceVariant)
            setTextColor(palette.onSurface)
            textSize = 14f
            setSingleLine(true)
            setPadding(dp(14), dp(8), dp(14), dp(8))
            background = expressiveSurfaceDrawable(palette.surfaceContainerHigh, palette.outlineVariant, dp(20))
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                    refreshLibraryPane()
                }
                override fun afterTextChanged(s: Editable?) {}
            })
        }
        pane.addView(librarySearchBox, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
            bottomMargin = dp(8)
        })

        libraryFilterRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
        }
        rebuildLibraryFilterChips()
        pane.addView(
            HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                addView(libraryFilterRow)
            },
            LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(10) }
        )

        libraryItemsContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        val scroll = ScrollView(this).apply {
            addView(libraryItemsContainer)
        }
        pane.addView(scroll, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        return pane
    }

    private fun rebuildLibraryFilterChips() {
        if (!::libraryFilterRow.isInitialized) return
        libraryFilterRow.removeAllViews()
        val filters = listOf(
            "all" to "All",
            "m3u8" to "M3U8 / HLS",
            "movie" to "Movies",
            "episode" to "Episodes",
            "continue" to "Continue Watching",
            "favorites" to "★ Favorites"
        )
        for ((code, label) in filters) {
            val btn = makeExpressivePillButton(label, filled = libraryFilter == code) {
                libraryFilter = code
                rebuildLibraryFilterChips()
                refreshLibraryPane()
            }
            libraryFilterRow.addView(btn, LinearLayout.LayoutParams(WRAP_CONTENT, dp(34)).apply {
                rightMargin = dp(6)
            })
        }
    }

    private fun buildTvGuidePane(): LinearLayout {
        val pane = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(16), dp(16), dp(16))
            background = expressiveSurfaceDrawable(palette.surfaceContainer, palette.outlineVariant, dp(28))
        }
        val hdr = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        hdr.addView(TextView(this).apply {
            text = "2D Programme Guide & Catch-up"
            textSize = 18f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
        }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
        hdr.addView(makeExpressivePillButton("Refresh", filled = false) {
            refreshTvGuidePane()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)))
        pane.addView(hdr, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(10) })

        tvGuideListContainer = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        pane.addView(ScrollView(this).apply { addView(tvGuideListContainer) }, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        return pane
    }

    private fun buildSharesPane(): LinearLayout {
        val pane = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(16), dp(16), dp(16))
            background = expressiveSurfaceDrawable(palette.surfaceContainer, palette.outlineVariant, dp(28))
        }
        val hdr = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        hdr.addView(TextView(this).apply {
            text = "Files, Servers & Cloud Shares"
            textSize = 18f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
        }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
        hdr.addView(makeExpressivePillButton("+ Add Share", filled = true) {
            showAddShareDialog()
        }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(38)))
        pane.addView(hdr, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(10) })

        sharesListContainer = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        pane.addView(ScrollView(this).apply { addView(sharesListContainer) }, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        return pane
    }

    private fun buildPluginsPane(): LinearLayout {
        val pane = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(16), dp(16), dp(16))
            background = expressiveSurfaceDrawable(palette.surfaceContainer, palette.outlineVariant, dp(28))
        }
        pane.addView(TextView(this).apply {
            text = "Plugins (IINA-Style Manifests)"
            textSize = 18f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
        }, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(10) })

        pluginsListContainer = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        pane.addView(ScrollView(this).apply { addView(pluginsListContainer) }, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        return pane
    }

    /**
     * Responsive width-clamped Settings view (`<= 760dp`, centered horizontally) so Preferences
     * never stretches awkwardly across 100% of tablet, foldable, desktop-mode, or Android TV screens.
     */
    private fun buildClampedSettingsPane(): ScrollView {
        val scroll = ScrollView(this).apply {
            isFillViewport = true
            background = expressiveSurfaceDrawable(palette.surfaceContainerLowest, palette.outlineVariant, dp(28))
        }
        val centeringFrame = FrameLayout(this).apply {
            setPadding(dp(16), dp(18), dp(16), dp(24))
        }
        settingsClampedColumn = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        val targetWidth = minOf(
            dp(740),
            (resources.displayMetrics.widthPixels - dp(64)).coerceAtLeast(dp(320))
        )
        centeringFrame.addView(
            settingsClampedColumn,
            FrameLayout.LayoutParams(targetWidth, WRAP_CONTENT, Gravity.TOP or Gravity.CENTER_HORIZONTAL)
        )
        scroll.addOnLayoutChangeListener { v, left, _, right, _, oldL, _, oldR, _ ->
            val w = right - left
            if (w != (oldR - oldL) && w > 0) {
                val clampedPx = (w - dp(36)).coerceIn(dp(280), dp(760))
                val lp = settingsClampedColumn.layoutParams as? FrameLayout.LayoutParams
                if (lp != null && lp.width != clampedPx) {
                    lp.width = clampedPx
                    settingsClampedColumn.layoutParams = lp
                }
            }
            val _unused = v
        }
        scroll.addView(centeringFrame)
        return scroll
    }

    private fun switchWorkspaceTab(tab: WorkspaceTab, animate: Boolean = true) {
        activeTab = tab
        if (!isWorkspaceVisible) {
            isWorkspaceVisible = true
            workspaceShell.visibility = View.VISIBLE
        }
        liveTvPane.visibility = if (tab == WorkspaceTab.LIVE_TV) View.VISIBLE else View.GONE
        videoTabOverlay.visibility = if (tab == WorkspaceTab.VIDEO) View.VISIBLE else View.GONE
        libraryPane.visibility = if (tab == WorkspaceTab.LIBRARY) View.VISIBLE else View.GONE
        tvGuidePane.visibility = if (tab == WorkspaceTab.TV_GUIDE) View.VISIBLE else View.GONE
        sharesPane.visibility = if (tab == WorkspaceTab.SHARES) View.VISIBLE else View.GONE
        pluginsPane.visibility = if (tab == WorkspaceTab.PLUGINS) View.VISIBLE else View.GONE
        settingsScrollHost.visibility = if (tab == WorkspaceTab.SETTINGS) View.VISIBLE else View.GONE

        updateTabButtonStyles()

        when (tab) {
            WorkspaceTab.LIVE_TV -> reloadChannelsOnly()
            WorkspaceTab.VIDEO -> syncVodTransportButtons()
            WorkspaceTab.LIBRARY -> refreshLibraryPane()
            WorkspaceTab.TV_GUIDE -> refreshTvGuidePane()
            WorkspaceTab.SHARES -> refreshSharesPane()
            WorkspaceTab.PLUGINS -> refreshPluginsPane()
            WorkspaceTab.SETTINGS -> refreshSettingsPane()
        }

        if (animate) {
            val activeView: View = when (tab) {
                WorkspaceTab.LIVE_TV -> liveTvPane
                WorkspaceTab.VIDEO -> videoTabOverlay
                WorkspaceTab.LIBRARY -> libraryPane
                WorkspaceTab.TV_GUIDE -> tvGuidePane
                WorkspaceTab.SHARES -> sharesPane
                WorkspaceTab.PLUGINS -> pluginsPane
                WorkspaceTab.SETTINGS -> settingsScrollHost
            }
            activeView.alpha = 0.82f
            activeView.scaleX = 0.985f
            activeView.scaleY = 0.985f
            activeView.animate()
                .alpha(1f)
                .scaleX(1f)
                .scaleY(1f)
                .setInterpolator(springInterpolator)
                .setDuration(210L)
                .start()
        }
    }

    private fun updateTabButtonStyles() {
        for ((tab, btn) in navTabButtons) {
            val active = tab == activeTab
            btn.setTextColor(if (active) palette.onPrimaryContainer else palette.onSurfaceVariant)
            btn.typeface = if (active) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            btn.background = expressiveSurfaceDrawable(
                if (active) palette.primaryContainer else Color.TRANSPARENT,
                if (active) palette.primary else Color.TRANSPARENT,
                dp(999)
            )
        }
        for ((tab, btn) in portraitTabButtons) {
            val active = tab == activeTab
            btn.setTextColor(if (active) palette.onPrimary else palette.onSecondaryContainer)
            btn.typeface = if (active) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            btn.background = expressiveSurfaceDrawable(
                if (active) palette.primary else palette.secondaryContainer,
                Color.TRANSPARENT,
                dp(999)
            )
        }
    }

    private fun rebuildThemeIfInitialized() {
        palette = resolveExpressivePalette(themeMode)
        if (::rootContainer.isInitialized) {
            val savedTab = activeTab
            setContentView(buildRootLayout())
            reloadCatalogAndUi()
            switchWorkspaceTab(savedTab, animate = false)
            renderStatisticsAndVodUi(player.stats, null)
        }
    }

    // MARK: - Dedicated Video Tab Routing & Controls

    private fun openVideoInDedicatedTab(
        title: String,
        url: String,
        mediaItemId: Long? = null,
        startPosMs: Long = 0L
    ) {
        player.playVodStream(
            title = title,
            url = url,
            mediaItemId = mediaItemId,
            startPositionMs = startPosMs
        )
        switchWorkspaceTab(WorkspaceTab.VIDEO)
        syncVodTransportButtons()
    }

    private fun syncVodTransportButtons() {
        if (!::vodPlayPauseBtn.isInitialized) return
        val title = player.currentMediaTitle
            ?: player.currentChannel?.name?.let { "$it (Live Stream)" }
            ?: "No Video Loaded — Select from Library or Open File / M3U8"
        vodTitleView.text = title
        val activeUrl = player.currentMediaUrl ?: player.currentChannel?.activeUrl ?: ""
        val protoBadge = if (activeUrl.isNotEmpty()) {
            CatalogRepository.classifyStreamProtocol(activeUrl).uppercase(Locale.US)
        } else {
            "VOD"
        }
        vodBadgeView.text = protoBadge
        vodPlayPauseBtn.text = if (player.isPlaying) "Pause" else "Play"
        vodSpeedBtn.text = String.format(Locale.US, "%.2gx", player.playbackSpeed)
        val resText = formatResolutionLabel(player.hlsMaxHeight)
        vodResolutionBtn.text = resText
        liveResolutionButton?.text = resText
        syncFullscreenButtons()
    }

    private fun formatResolutionLabel(maxHeight: Int): String =
        if (maxHeight <= 0) "Res: Auto" else "Res: ${maxHeight}p"

    private fun formatDurationMs(ms: Long): String {
        val totalSec = (ms.coerceAtLeast(0L)) / 1000L
        val h = totalSec / 3600L
        val m = (totalSec % 3600L) / 60L
        val s = totalSec % 60L
        return if (h > 0L) {
            String.format(Locale.US, "%d:%02d:%02d", h, m, s)
        } else {
            String.format(Locale.US, "%02d:%02d", m, s)
        }
    }

    private fun showHlsResolutionPickerDialog() {
        val discovered = player.stats.availableHlsHeights
        val candidateHeights = (discovered + listOf(2160, 1440, 1080, 720, 480, 360))
            .filter { it > 0 }
            .distinct()
            .sortedDescending()

        val entries = ArrayList<Pair<Int, String>>()
        val cur = player.hlsMaxHeight
        entries.add(0 to "${if (cur == 0) "✓ " else ""}Auto (Adaptive Best Variant)")
        for (h in candidateHeights) {
            val tag = if (discovered.contains(h)) " · Stream Variant" else ""
            val mark = if (cur == h) "✓ " else ""
            entries.add(h to "${mark}${h}p Max Resolution$tag")
        }

        AlertDialog.Builder(this)
            .setTitle("M3U8 / HLS Resolution Control")
            .setItems(entries.map { it.second }.toTypedArray()) { _, idx ->
                val chosenHeight = entries[idx].first
                player.applyHlsMaxHeight(chosenHeight)
                persistSettingsPatch("hlsMaxHeight" to chosenHeight)
                syncVodTransportButtons()
                if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
                Toast.makeText(
                    this,
                    if (chosenHeight == 0) "M3U8 Resolution: Auto" else "M3U8 Max Resolution: ${chosenHeight}p",
                    Toast.LENGTH_SHORT
                ).show()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    // MARK: - Library, TV Guide, Shares, Plugins & Clamped Settings Refreshers

    private fun refreshLibraryPane() {
        if (!::libraryItemsContainer.isInitialized) return
        libraryItemsContainer.removeAllViews()

        val q = if (::librarySearchBox.isInitialized) librarySearchBox.text?.toString()?.trim() ?: "" else ""
        val rawArr: JSONArray = runCatching {
            when {
                q.isNotEmpty() -> catalog.searchMediaItems(q, limit = 150)
                libraryFilter == "movie" -> catalog.listMediaItems(mediaKind = "movie", limit = 150)
                libraryFilter == "episode" -> catalog.listMediaItems(mediaKind = "episode", limit = 150)
                libraryFilter == "continue" -> catalog.listMediaItems(continueWatching = true, limit = 150)
                libraryFilter == "favorites" -> catalog.listMediaItems(favoritesOnly = true, limit = 150)
                else -> catalog.listMediaItems(limit = 150)
            }
        }.getOrElse { JSONArray() }

        val matched = ArrayList<JSONObject>()
        for (i in 0 until rawArr.length()) {
            val o = rawArr.optJSONObject(i) ?: continue
            if (libraryFilter == "m3u8") {
                val url = o.optString("streamUrl", "")
                val ext = o.optString("containerExt", "").lowercase(Locale.US)
                if (CatalogRepository.classifyStreamProtocol(url) != "m3u8" && ext != "m3u8" && ext != "m3u") {
                    continue
                }
            }
            matched.add(o)
        }

        if (matched.isEmpty()) {
            libraryItemsContainer.addView(TextView(this).apply {
                text = "No matching Library items. Tap '+ Add URL / M3U8', 'Open File', or scan a Share."
                setTextColor(palette.onSurfaceVariant)
                textSize = 14f
                setPadding(dp(8), dp(18), dp(8), dp(18))
            })
            return
        }

        for (item in matched) {
            val itemId = item.optLong("id")
            val title = item.optString("cleanTitle").ifBlank { item.optString("title", "Media") }
            val url = item.optString("streamUrl")
            val posMs = item.optLong("positionMs", 0L)
            val durMs = item.optLong("durationMs", 0L)
            val isFav = item.optBoolean("isFavorite", false)
            val proto = CatalogRepository.classifyStreamProtocol(url).uppercase(Locale.US)
            val badges = listOfNotNull(
                proto.takeIf { it.isNotBlank() },
                item.optString("resolutionTag").takeIf { it.isNotBlank() },
                item.optString("hdrTag").takeIf { it.isNotBlank() },
                item.optString("audioTag").takeIf { it.isNotBlank() },
                if (posMs > 0L && durMs > 0L) "${formatDurationMs(posMs)} / ${formatDurationMs(durMs)}" else null
            ).joinToString(" · ")

            val card = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(14), dp(12), dp(14), dp(12))
                background = expressiveSurfaceDrawable(palette.surfaceContainerHigh, palette.outlineVariant, dp(20))
            }
            val textCol = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setOnClickListener {
                    openVideoInDedicatedTab(title = title, url = url, mediaItemId = itemId, startPosMs = posMs)
                }
            }
            textCol.addView(TextView(this).apply {
                text = if (isFav) "★ $title" else title
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(palette.onSurface)
            })
            if (badges.isNotEmpty()) {
                textCol.addView(TextView(this).apply {
                    text = badges
                    textSize = 12f
                    setTextColor(palette.onSurfaceVariant)
                })
            }
            card.addView(textCol, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply { rightMargin = dp(8) })

            card.addView(makeExpressivePillButton("Play", filled = true) {
                openVideoInDedicatedTab(title = title, url = url, mediaItemId = itemId, startPosMs = posMs)
            }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)).apply { rightMargin = dp(6) })

            card.addView(makeExpressivePillButton(if (isFav) "★" else "☆", filled = false) {
                catalog.setMediaItemFavorite(itemId, !isFav)
                refreshLibraryPane()
            }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)).apply { rightMargin = dp(6) })

            card.addView(makeDestructivePillButton("Delete") {
                if (catalog.deleteMediaItem(itemId)) {
                    Toast.makeText(this, "Deleted '$title' from Library", Toast.LENGTH_SHORT).show()
                    refreshLibraryPane()
                }
            }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)))

            libraryItemsContainer.addView(card, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
                bottomMargin = dp(8)
            })
        }
    }

    private fun showAddLibraryUrlDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(4))
        }
        val titleIn = EditText(this).apply { hint = "Optional Title" }
        val urlIn = EditText(this).apply { hint = "https://example.com/vod.m3u8 or /sdcard/Movies/film.mkv" }
        box.addView(titleIn)
        box.addView(urlIn)

        AlertDialog.Builder(this)
            .setTitle("Add Video or M3U8 Stream to Library")
            .setView(box)
            .setPositiveButton("Add & Play in Video Tab") { _, _ ->
                val u = urlIn.text.toString().trim()
                val t = titleIn.text.toString().trim().ifEmpty { null }
                if (u.isNotEmpty()) {
                    val obj = runCatching { catalog.importLocalMediaPath(u, t) }.getOrNull()
                    val cleanTitle = obj?.optString("cleanTitle")?.ifBlank { t ?: "Video Stream" } ?: (t ?: "Video Stream")
                    val id = obj?.optLong("id")?.takeIf { it > 0L }
                    refreshLibraryPane()
                    openVideoInDedicatedTab(title = cleanTitle, url = u, mediaItemId = id, startPosMs = 0L)
                }
            }
            .setNeutralButton("Add Only") { _, _ ->
                val u = urlIn.text.toString().trim()
                val t = titleIn.text.toString().trim().ifEmpty { null }
                if (u.isNotEmpty()) {
                    runCatching { catalog.importLocalMediaPath(u, t) }
                    refreshLibraryPane()
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun confirmClearLibraryDialog() {
        AlertDialog.Builder(this)
            .setTitle("Clear Media Library?")
            .setMessage("Remove all indexed media items from your local Library? Connected Shares and Live TV playlists are preserved.")
            .setPositiveButton("Clear All") { _, _ ->
                val removed = catalog.clearMediaItems(0L)
                Toast.makeText(this, "Removed $removed item(s) from Library", Toast.LENGTH_SHORT).show()
                refreshLibraryPane()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun refreshTvGuidePane() {
        if (!::tvGuideListContainer.isInitialized) return
        tvGuideListContainer.removeAllViews()
        val now = System.currentTimeMillis() / 1000L
        val rows = runCatching {
            catalog.listTvGuideGrid(0L, now - 1800L, now + 6 * 3600L, now, 50)
        }.getOrElse { JSONArray() }

        if (rows.length() == 0) {
            tvGuideListContainer.addView(TextView(this).apply {
                text = "Import an M3U/M3U8 playlist and sync XMLTV EPG to view the TV Guide."
                setTextColor(palette.onSurfaceVariant)
                textSize = 14f
                setPadding(dp(8), dp(16), dp(8), dp(16))
            })
            return
        }

        for (i in 0 until rows.length()) {
            val r = rows.optJSONObject(i) ?: continue
            val ch = r.getJSONObject("channel")
            val chId = ch.optLong("id")
            val chName = ch.optString("name")
            val progs = r.optJSONArray("programmes") ?: JSONArray()
            val summary = if (progs.length() == 0) {
                "Live broadcast"
            } else {
                buildString {
                    for (j in 0 until minOf(3, progs.length())) {
                        if (j > 0) append("  ·  ")
                        val p = progs.getJSONObject(j)
                        if (p.optBoolean("isLive")) append("● ")
                        else if (!p.isNull("catchupUrl") && p.optString("catchupUrl").isNotBlank()) append("↺ ")
                        append(p.optString("title"))
                    }
                }
            }
            val rowCard = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(14), dp(12), dp(14), dp(12))
                background = expressiveSurfaceDrawable(palette.surfaceContainerHigh, palette.outlineVariant, dp(20))
                setOnClickListener {
                    val target = channels.firstOrNull { it.id == chId }
                        ?: catalog.listChannels().firstOrNull { it.id == chId }
                    if (target != null) {
                        playChannel(target, hideWorkspaceOnSelect = isTelevision)
                        switchWorkspaceTab(WorkspaceTab.LIVE_TV)
                    }
                }
            }
            val col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this).apply {
                text = chName
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(palette.onSurface)
            })
            col.addView(TextView(this).apply {
                text = summary
                textSize = 12.5f
                setTextColor(palette.onSurfaceVariant)
            })
            rowCard.addView(col, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
            tvGuideListContainer.addView(rowCard, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
                bottomMargin = dp(8)
            })
        }
    }

    private fun refreshSharesPane() {
        if (!::sharesListContainer.isInitialized) return
        sharesListContainer.removeAllViews()
        val shares = runCatching { catalog.listMediaShares() }.getOrElse { JSONArray() }
        if (shares.length() == 0) {
            sharesListContainer.addView(TextView(this).apply {
                text = "Connect SMB, WebDAV/OpenList, Plex, Jellyfin, Emby, DLNA, FTP, Google Drive, Dropbox, OneDrive, or local folders."
                setTextColor(palette.onSurfaceVariant)
                textSize = 14f
                setPadding(dp(8), dp(16), dp(8), dp(16))
            })
            return
        }
        for (i in 0 until shares.length()) {
            val s = shares.optJSONObject(i) ?: continue
            val sid = s.optLong("id")
            val name = s.optString("name")
            val proto = s.optString("protocol").uppercase(Locale.US)
            val count = s.optInt("itemCount")

            val card = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(14), dp(12), dp(14), dp(12))
                background = expressiveSurfaceDrawable(palette.surfaceContainerHigh, palette.outlineVariant, dp(20))
            }
            val col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this).apply {
                text = "$name [$proto]"
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(palette.onSurface)
            })
            col.addView(TextView(this).apply {
                text = "$count indexed item(s) · ${s.optString("endpointUrl")}"
                textSize = 12f
                setTextColor(palette.onSurfaceVariant)
            })
            card.addView(col, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply { rightMargin = dp(8) })
            card.addView(makeExpressivePillButton("Scan", filled = true) {
                Toast.makeText(this, "Scanning $name…", Toast.LENGTH_SHORT).show()
                uiScope.launch(Dispatchers.IO) {
                    val msg = runCatching { catalog.scanMediaShare(sid).optString("message", "Scanned!") }
                        .getOrElse { "Scan error: ${it.message}" }
                    withContext(Dispatchers.Main) {
                        Toast.makeText(this@MainActivity, msg, Toast.LENGTH_LONG).show()
                        refreshSharesPane()
                    }
                }
            }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)).apply { rightMargin = dp(6) })
            card.addView(makeDestructivePillButton("Delete") {
                catalog.deleteMediaShare(sid)
                refreshSharesPane()
            }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)))

            sharesListContainer.addView(card, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
                bottomMargin = dp(8)
            })
        }
    }

    private fun showAddShareDialog() {
        val form = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(12), dp(18), dp(4))
        }
        val protoEt = EditText(this).apply {
            hint = "Protocol: webdav, plex, jellyfin, emby, gdrive, dropbox, onedrive, smb, local, ftp, dlna"
            setText("webdav")
        }
        val nameEt = EditText(this).apply { hint = "Display Name" }
        val urlEt = EditText(this).apply { hint = "Endpoint URL or mounted path" }
        val userEt = EditText(this).apply { hint = "Username (optional)" }
        val tokenEt = EditText(this).apply {
            hint = "Password / API Token / OAuth Token"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        }
        listOf(protoEt, nameEt, urlEt, userEt, tokenEt).forEach { form.addView(it) }
        AlertDialog.Builder(this)
            .setTitle("Add Server or Cloud Drive")
            .setView(form)
            .setPositiveButton("Save") { _, _ ->
                val payload = JSONObject()
                    .put("name", nameEt.text.toString().ifBlank { protoEt.text.toString().uppercase(Locale.US) })
                    .put("protocol", protoEt.text.toString().trim().lowercase(Locale.US))
                    .put("endpointUrl", urlEt.text.toString().trim())
                    .put("username", userEt.text.toString().trim())
                    .put("secretToken", tokenEt.text.toString().trim())
                    .toString()
                runCatching { catalog.upsertMediaShare(payload) }
                refreshSharesPane()
                Toast.makeText(this, "Share saved!", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun refreshPluginsPane() {
        if (!::pluginsListContainer.isInitialized) return
        pluginsListContainer.removeAllViews()
        val list = runCatching { catalog.listPlugins() }.getOrElse { JSONArray() }
        for (i in 0 until list.length()) {
            val p = list.optJSONObject(i) ?: continue
            val id = p.optString("identifier")
            val name = p.optString("name")
            val ver = p.optString("version")
            val desc = p.optString("description")
            val enabled = p.optBoolean("enabled")

            val card = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(14), dp(12), dp(14), dp(12))
                background = expressiveSurfaceDrawable(palette.surfaceContainerHigh, palette.outlineVariant, dp(20))
            }
            val col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
            col.addView(TextView(this).apply {
                text = "$name v$ver"
                textSize = 15f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(palette.onSurface)
            })
            if (desc.isNotBlank()) {
                col.addView(TextView(this).apply {
                    text = desc
                    textSize = 12f
                    setTextColor(palette.onSurfaceVariant)
                })
            }
            card.addView(col, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply { rightMargin = dp(8) })
            card.addView(makeExpressivePillButton(if (enabled) "Enabled" else "Off", filled = enabled) {
                catalog.setPluginEnabled(id, !enabled)
                refreshPluginsPane()
            }, LinearLayout.LayoutParams(WRAP_CONTENT, dp(36)))

            pluginsListContainer.addView(card, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
                bottomMargin = dp(8)
            })
        }
    }

    private fun refreshSettingsPane() {
        if (!::settingsClampedColumn.isInitialized) return
        settingsClampedColumn.removeAllViews()
        val st = runCatching { catalog.getRawSettingsJson() }.getOrElse { JSONObject() }

        settingsClampedColumn.addView(TextView(this).apply {
            text = "Preferences"
            textSize = 22f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onSurface)
        }, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(4) })

        settingsClampedColumn.addView(TextView(this).apply {
            text = "Material Design 3 Expressive · 100% Local On-Device Playback (Zero User Data Collection)"
            textSize = 12.5f
            setTextColor(palette.onSurfaceVariant)
        }, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(14) })

        fun addSectionCard(sectionTitle: String, rows: List<Triple<String, String, () -> Unit>>) {
            val card = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(16), dp(14), dp(16), dp(10))
                background = expressiveSurfaceDrawable(palette.surfaceContainer, palette.outlineVariant, dp(24))
            }
            card.addView(TextView(this).apply {
                text = sectionTitle
                textSize = 13f
                typeface = Typeface.DEFAULT_BOLD
                setTextColor(palette.primary)
            }, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(8) })

            for ((label, value, action) in rows) {
                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    setPadding(dp(10), dp(10), dp(10), dp(10))
                    background = expressiveSurfaceDrawable(palette.surfaceContainerHigh, Color.TRANSPARENT, dp(16))
                    setOnClickListener { action() }
                }
                row.addView(TextView(this).apply {
                    text = label
                    textSize = 14f
                    setTextColor(palette.onSurface)
                }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply { rightMargin = dp(8) })
                row.addView(TextView(this).apply {
                    text = value
                    textSize = 12.5f
                    typeface = Typeface.DEFAULT_BOLD
                    setTextColor(palette.onPrimaryContainer)
                    setPadding(dp(12), dp(5), dp(12), dp(5))
                    background = expressiveSurfaceDrawable(palette.primaryContainer, Color.TRANSPARENT, dp(999))
                })
                card.addView(row, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
                    bottomMargin = dp(6)
                })
            }
            settingsClampedColumn.addView(card, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply {
                bottomMargin = dp(12)
            })
        }

        addSectionCard(
            "Playback & M3U8 Resolution",
            listOf(
                Triple("M3U8 / HLS Max Resolution", if (player.hlsMaxHeight <= 0) "Auto" else "${player.hlsMaxHeight}p") {
                    showHlsResolutionPickerDialog()
                },
                Triple("Player Engine", st.optString("enginePreference", "auto").uppercase(Locale.US)) {
                    val engines = listOf("auto", "rust", "native_fallback", "mpv")
                    val cur = st.optString("enginePreference", "auto")
                    val next = engines[(engines.indexOf(cur) + 1) % engines.size]
                    player.engineMode = engineModeFromPreference(next)
                    persistSettingsPatch("enginePreference" to next)
                    refreshSettingsPane()
                },
                Triple("Video Decode Mode", player.decodeMode.uppercase(Locale.US)) {
                    showDecodeModePicker()
                },
                Triple("Playback Statistics Overlay", if (showStatsPane) "ON" else "OFF") {
                    showStatsPane = !showStatsPane
                    persistSettingsPatch("showDiagnosticsHud" to showStatsPane)
                    renderStatisticsAndVodUi(player.stats, null)
                    refreshSettingsPane()
                },
                Triple("Background Off-Screen Audio", if (player.backgroundPlayOffscreen) "ON" else "OFF") {
                    val nv = !player.backgroundPlayOffscreen
                    player.backgroundPlayOffscreen = nv
                    persistSettingsPatch("backgroundPlayOffscreen" to nv)
                    refreshSettingsPane()
                },
                Triple("Skip Intros (IntroDB)", st.optString("skipIntroMode", "button").uppercase(Locale.US)) {
                    val modes = listOf("off", "button", "auto")
                    val cur = st.optString("skipIntroMode", "button")
                    val next = modes[(modes.indexOf(cur) + 1) % modes.size]
                    persistSettingsPatch("skipIntroMode" to next)
                    refreshSettingsPane()
                }
            )
        )

        addSectionCard(
            "Material 3 Expressive Appearance & Layout",
            listOf(
                Triple("Expressive Theme", themeMode.uppercase(Locale.US)) {
                    val modes = listOf("dark_cinema", "material_you", "amoled_black", "light", "system")
                    val next = modes[(modes.indexOf(themeMode) + 1) % modes.size]
                    themeMode = next
                    persistSettingsPatch("themeMode" to next)
                    rebuildThemeIfInitialized()
                },
                Triple("Navigation Rail Width", "${sidebarWidthDp} dp") {
                    val widths = listOf(180, 220, 240, 280, 340)
                    val idx = widths.indexOfFirst { abs(it - sidebarWidthDp) <= 15 }
                    sidebarWidthDp = widths[(idx + 1) % widths.size]
                    persistSettingsPatch("sidebarWidth" to sidebarWidthDp)
                    applyAdaptiveNavigationLayout(resources.configuration)
                    refreshSettingsPane()
                },
                Triple("Explicit Player Full Screen", if (isFullscreen) "Active" else "Enter") {
                    setFullscreenMode(!isFullscreen)
                }
            )
        )

        addSectionCard(
            "Audio, HDR & Subtitles",
            listOf(
                Triple("HDR Output Preference", player.hdrPreference.uppercase(Locale.US)) {
                    showHdrModePicker()
                },
                Triple("Audio Output Mode", player.audioOutputMode.uppercase(Locale.US)) {
                    val modes = listOf("auto", "stereo", "surround", "passthrough", "spatial")
                    val cur = player.audioOutputMode
                    val next = modes[(modes.indexOf(cur) + 1) % modes.size]
                    player.audioOutputMode = next
                    persistSettingsPatch("audioOutputMode" to next)
                    refreshSettingsPane()
                },
                Triple("Subtitles, Sync & Styling", if (player.subtitlesEnabled) "ON" else "OFF") {
                    showSubtitleOptionsDialog()
                },
                Triple("AI / Sharp Upscaling", st.optString("upscalingMode", "off").uppercase(Locale.US)) {
                    val modes = listOf("off", "lanczos", "ai_cas")
                    val cur = st.optString("upscalingMode", "off")
                    val next = modes[(modes.indexOf(cur) + 1) % modes.size]
                    persistSettingsPatch("upscalingMode" to next)
                    refreshSettingsPane()
                }
            )
        )

        val mcpBadge = if (catalog.isMcpRunning) "ON :$mcpConfiguredPort" else "OFF"
        addSectionCard(
            "Network, MCP, Sync & Backup",
            listOf(
                Triple("IPv4/IPv6 Stack, Smart Routing & Proxy", player.ipStackMode.uppercase(Locale.US)) {
                    showNetworkProxyDialog()
                },
                Triple("MCP Server & Bearer Auth", mcpBadge) {
                    showMcpServerDialog()
                },
                Triple("Send to TV (Discover LAN Ferrite TVs)", "Scan") {
                    uiScope.launch(Dispatchers.IO) {
                        val peers = catalog.discoverSendToTvPeers()
                        withContext(Dispatchers.Main) {
                            Toast.makeText(this@MainActivity, "Found ${peers.length()} Ferrite TV receiver(s)", Toast.LENGTH_SHORT).show()
                        }
                    }
                },
                Triple("Export Backup (.ferritebackup.json)", "Export") {
                    exportBackupLauncher.launch("ferrite-backup.ferritebackup.json")
                },
                Triple("Restore Backup", "Import") {
                    restoreBackupLauncher.launch(arrayOf("application/json", "*/*"))
                },
                Triple("Cloud Sync (WebDAV)", "Push / Pull") {
                    AlertDialog.Builder(this)
                        .setTitle("Cloud Sync (WebDAV)")
                        .setItems(arrayOf("Push Library Now", "Pull Library Now")) { _, idx ->
                            uiScope.launch(Dispatchers.IO) {
                                val msg = runCatching {
                                    if (idx == 0) catalog.pushCloudSync() else catalog.pullCloudSync()
                                }.getOrElse { it.message ?: "Sync failed" }
                                withContext(Dispatchers.Main) {
                                    Toast.makeText(this@MainActivity, msg, Toast.LENGTH_LONG).show()
                                    applyPersistedSettingsToRuntime()
                                    reloadCatalogAndUi()
                                }
                            }
                        }
                        .setNegativeButton("Cancel", null)
                        .show()
                },
                Triple("Parental Controls PIN", if (st.optBoolean("parentalControlsEnabled")) "ON" else "OFF") {
                    val et = EditText(this).apply {
                        hint = "Enter 4-digit PIN (blank clears)"
                        inputType = InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD
                    }
                    AlertDialog.Builder(this)
                        .setTitle("Parental PIN")
                        .setView(et)
                        .setPositiveButton("Save") { _, _ ->
                            val pin = et.text.toString().trim()
                            catalog.setParentalPin(pin)
                            persistSettingsPatch("parentalControlsEnabled" to pin.isNotEmpty())
                            refreshSettingsPane()
                        }
                        .setNegativeButton("Cancel", null)
                        .show()
                },
                Triple("Codec Policy & Zero-Collection Privacy", "Inspect") {
                    showEngineCapabilitiesDialog()
                }
            )
        )
    }

    private fun applySubtitleOverlayStyle() {
        if (!::subtitleTextView.isInitialized) return
        val baseSize = (if (isTelevision) 19f else 16f) * subtitleScale.coerceIn(0.6f, 2.2f)
        subtitleTextView.textSize = baseSize

        val parsedColor = runCatching {
            val hex = subtitleColor.trim().let { if (it.startsWith("#")) it else "#$it" }
            Color.parseColor(hex)
        }.getOrDefault(Color.WHITE)
        subtitleTextView.setTextColor(parsedColor)

        val baseFamily = when (subtitleFontFamily.lowercase(Locale.US)) {
            "sans" -> Typeface.SANS_SERIF
            "serif" -> Typeface.SERIF
            "mono" -> Typeface.MONOSPACE
            else -> Typeface.DEFAULT
        }
        subtitleTextView.typeface = Typeface.create(
            baseFamily,
            if (subtitleBold) Typeface.BOLD else Typeface.NORMAL
        )

        val alpha = (subtitleBgOpacity.coerceIn(0.15f, 0.95f) * 255f).toInt()
        when (subtitleStyle.lowercase(Locale.US)) {
            "outline" -> {
                subtitleTextView.background = null
                subtitleTextView.setShadowLayer(6f, 0f, 0f, Color.BLACK)
            }
            "shadow" -> {
                subtitleTextView.background = null
                subtitleTextView.setShadowLayer(8f, 2f, 3f, Color.BLACK)
            }
            "cinema" -> {
                subtitleTextView.setShadowLayer(3f, 0f, 1f, Color.BLACK)
                subtitleTextView.background = GradientDrawable().apply {
                    shape = GradientDrawable.RECTANGLE
                    cornerRadius = dp(6).toFloat()
                    setColor(Color.argb(alpha.coerceAtLeast(180), 0, 0, 0))
                }
            }
            else -> {
                subtitleTextView.setShadowLayer(4f, 0f, 2f, Color.BLACK)
                subtitleTextView.background = GradientDrawable().apply {
                    shape = GradientDrawable.RECTANGLE
                    cornerRadius = dp(12).toFloat()
                    setColor(Color.argb(alpha, 8, 12, 20))
                }
            }
        }

        val lp = subtitleTextView.layoutParams as? FrameLayout.LayoutParams
        if (lp != null) {
            lp.gravity = when (subtitlePosition.lowercase(Locale.US)) {
                "top" -> Gravity.TOP or Gravity.CENTER_HORIZONTAL
                "middle" -> Gravity.CENTER
                else -> Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL
            }
            val topMargin = if (subtitlePosition.equals("top", ignoreCase = true)) dp(36) else dp(16)
            val bottomMargin = if (subtitlePosition.equals("bottom", ignoreCase = true)) dp(42) else dp(16)
            lp.setMargins(dp(32), topMargin, dp(32), bottomMargin)
            subtitleTextView.layoutParams = lp
        }
    }

    private fun reloadCatalogAndUi() {
        groups = catalog.listGroups()
        val groupLabels = mutableListOf("All Channels", "★ Favorites")
        groupLabels.addAll(groups.map { "${it.name} (${it.channelCount})" })

        groupListView.adapter = createExpressiveListAdapter(groupLabels)
        groupListView.setOnItemClickListener { _, _, pos, _ ->
            when (pos) {
                0 -> {
                    favoritesOnly = false
                    activeGroupFilter = null
                }
                1 -> {
                    favoritesOnly = true
                    activeGroupFilter = null
                }
                else -> {
                    favoritesOnly = false
                    activeGroupFilter = groups.getOrNull(pos - 2)?.name
                }
            }
            reloadChannelsOnly()
        }

        nowPlaying = catalog.listNowPlaying()
        reloadChannelsOnly()
        if (activeTab == WorkspaceTab.LIBRARY) refreshLibraryPane()
    }

    private fun reloadChannelsOnly() {
        if (!::channelListView.isInitialized) return
        channels = catalog.listChannelsFiltered(
            playlistId = 0L,
            groupName = activeGroupFilter,
            favoritesOnly = favoritesOnly,
            streamFilter = liveStreamProtocolFilter,
            searchQuery = searchQuery
        )

        val rows = channels.mapIndexed { idx, ch ->
            val fav = if (ch.isFavorite) " ★" else ""
            val cu = if (ch.hasCatchup) " ↺" else ""
            val proto = CatalogRepository.classifyStreamProtocol(ch.activeUrl).uppercase(Locale.US)
            val epg = nowPlaying[ch.id]?.let { " · ${it.title}" } ?: " · ${ch.groupName}"
            "${idx + 1}. ${ch.name}$fav$cu [$proto]$epg"
        }
        channelListView.adapter = createExpressiveListAdapter(rows)
    }

    private fun createExpressiveListAdapter(items: List<String>): ArrayAdapter<String> =
        object : ArrayAdapter<String>(this, android.R.layout.simple_list_item_1, items) {
            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val tv = (super.getView(position, convertView, parent) as TextView)
                tv.setTextColor(palette.onSurface)
                tv.textSize = 13.5f
                tv.setPadding(dp(12), dp(9), dp(12), dp(9))
                return tv
            }
        }

    private fun playChannel(channel: ChannelRecord, hideWorkspaceOnSelect: Boolean) {
        val streamRoutes = catalog.getStreams(channel.id)
        player.playChannel(channel, streamRoutes)
        if (hideWorkspaceOnSelect) {
            isWorkspaceVisible = false
            workspaceShell.visibility = View.GONE
            syncFullscreenButtons()
        }
    }

    private fun zapRelative(delta: Int) {
        if (channels.isEmpty()) return
        val curId = player.currentChannel?.id
        val curIdx = channels.indexOfFirst { it.id == curId }
        val nextIdx = if (curIdx < 0) 0 else (curIdx + delta + channels.size) % channels.size
        playChannel(channels[nextIdx], hideWorkspaceOnSelect = false)
    }

    private fun renderStatisticsAndVodUi(t: PlaybackStats, errMsg: String?) {
        if (errMsg != null) {
            Toast.makeText(this, errMsg, Toast.LENGTH_SHORT).show()
        }

        if (t.width > 0 && t.height > 0 && (t.width != lastVideoWidth || t.height != lastVideoHeight)) {
            lastVideoWidth = t.width
            lastVideoHeight = t.height
            updateVideoSurfaceAspectRatio(t.width, t.height)
        }

        // Update dedicated Video (VOD) scrubber & timecodes
        if (::vodSeekBar.isInitialized) {
            syncVodTransportButtons()
            if (!isScrubbingVod) {
                vodTimeElapsedView.text = formatDurationMs(t.positionMs)
                vodTimeTotalView.text = if (t.durationMs > 0L) formatDurationMs(t.durationMs) else "LIVE"
                vodSeekBar.isEnabled = t.durationMs > 0L
                vodSeekBar.progress = if (t.durationMs > 0L) {
                    ((t.positionMs * 1000L) / t.durationMs).toInt().coerceIn(0, 1000)
                } else {
                    0
                }
            }
        }

        // Live subtitle overlay
        if (player.subtitlesEnabled && t.activeSubtitle.isNotBlank() && t.engineName != "IDLE") {
            subtitleTextView.text = t.activeSubtitle
            subtitleTextView.visibility = View.VISIBLE
        } else {
            subtitleTextView.visibility = View.GONE
        }

        if (!showStatsPane || t.engineName == "IDLE") {
            statsCardView.visibility = View.GONE
            return
        }
        statsCardView.visibility = View.VISIBLE

        val res = if (t.width > 0 && t.height > 0) {
            val scan = if (t.isInterlaced) "i" else "p"
            val fpsStr = if (t.fps > 0.5f) String.format(Locale.US, "@%.0ffps", t.fps) else ""
            val hdr = if (t.hdrBadge.isNotEmpty()) " · ${t.hdrBadge}" else ""
            "${t.width}x${t.height}$scan$fpsStr · ${t.bitDepth}b$hdr"
        } else "—"
        val zap = t.startupMs?.let { " · ${it}ms" } ?: ""
        val decBadge = if (t.decodeBadge.isNotEmpty()) " [${t.decodeBadge}]" else ""
        val decName = t.decoderName.ifBlank { t.decodeBadge.ifBlank { "Auto" } }
        val incoming = t.incomingCodec.ifBlank {
            listOfNotNull(
                t.videoCodec.takeIf { it.isNotBlank() && it != "—" },
                t.incomingAudioCodec.takeIf { it.isNotBlank() }
            ).joinToString(" + ").ifBlank { "Probing…" }
        }
        val playFormat = t.playbackFormat.ifBlank {
            val outMode = when (player.audioOutputMode) {
                "passthrough" -> "IEC 61937 Bitstream"
                "surround" -> "5.1/7.1 PCM"
                else -> "AudioTrack PCM"
            }
            "Surface ${t.bitDepth}-bit ${t.hdrBadge.ifBlank { "SDR" }} · $outMode"
        }
        val hlsCapTag = if (t.activeHlsMaxHeight > 0) " · Cap ${t.activeHlsMaxHeight}p" else ""
        val streamStats = if (t.tsPackets > 0L) {
            String.format(
                Locale.US,
                "%.2f Mbps · %.2fx · Buf %.0fms · %d CC · Drop %d%s",
                t.bitrateMbps,
                t.playbackRate,
                t.bufferedMs,
                t.ccDiscontinuities,
                t.droppedFrames,
                hlsCapTag
            )
        } else {
            String.format(
                Locale.US,
                "%.2f Mbps · %.2fx · Buf %.0fms · Drop %d%s",
                t.bitrateMbps,
                t.playbackRate,
                t.bufferedMs,
                t.droppedFrames,
                hlsCapTag
            )
        }
        val sysSummary = buildString {
            append(String.format(Locale.US, "CPU %.1f%% · RAM %.0fMB", t.cpuPercent, t.memoryMb))
            t.vramMb?.takeIf { it > 0.5 }?.let {
                append(String.format(Locale.US, " · GPU %.0fMB", it))
            }
        }
        statsCardView.text = buildString {
            append("${t.engineName}$decBadge$zap\n")
            append("INCOM : $incoming\n")
            append("FORMAT: $playFormat\n")
            append("VIDEO : $res · $decName\n")
            append("AUDIO : ${t.audioSummary}\n")
            append("STREAM: $streamStats\n")
            append("SYS   : $sysSummary")
            if (t.networkBadge.isNotEmpty()) {
                append("\nNET   : ${t.networkBadge} · R#${player.activeRouteIdx + 1}")
            }
        }
    }

    // MARK: - IPTV Importer (M3U / M3U8 URL, Xtream Codes, Local File SAF, & LAN Web Drop)

    private fun showImportDialog() {
        val options = arrayOf(
            "M3U / M3U8 Playlist URL + XMLTV EPG",
            "Xtream Codes Account",
            "Local .m3u / .m3u8 / Video File",
            "LAN Web Drop (Send from Phone/PC)"
        )
        AlertDialog.Builder(this)
            .setTitle("Add Source or M3U8")
            .setItems(options) { _, which ->
                when (which) {
                    0 -> showM3uUrlDialog()
                    1 -> showXtreamDialog()
                    2 -> pickLocalM3uLauncher.launch(
                        arrayOf(
                            "application/vnd.apple.mpegurl",
                            "application/x-mpegurl",
                            "audio/x-mpegurl",
                            "text/plain",
                            "video/*",
                            "*/*"
                        )
                    )
                    3 -> showLanDropDialog()
                }
            }
            .show()
    }

    private fun showM3uUrlDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(4))
        }
        val nameIn = EditText(this).apply { hint = "Source Name (e.g. Living Room)" }
        val urlIn = EditText(this).apply { hint = "https://example.com/playlist.m3u8" }
        val epgIn = EditText(this).apply { hint = "Optional https://example.com/epg.xml.gz" }
        box.addView(nameIn); box.addView(urlIn); box.addView(epgIn)

        AlertDialog.Builder(this)
            .setTitle("Import M3U / M3U8 Playlist")
            .setView(box)
            .setPositiveButton("Import") { _, _ ->
                val url = urlIn.text.toString().trim()
                val name = nameIn.text.toString().trim().ifEmpty { "M3U8 Playlist" }
                val epg = epgIn.text.toString().trim()
                if (url.isNotEmpty()) {
                    uiScope.launch {
                        try {
                            val sum = catalog.importPlaylistUrl(name = name, url = url)
                            val targetEpg = epg.ifEmpty { sum.epgUrl ?: "" }
                            if (targetEpg.isNotEmpty()) catalog.syncEpgUrl(targetEpg)
                            reloadCatalogAndUi()
                        } catch (t: Throwable) {
                            Toast.makeText(this@MainActivity, t.message ?: "Import failed", Toast.LENGTH_LONG).show()
                        }
                    }
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun showXtreamDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(4))
        }
        val nameIn = EditText(this).apply { hint = "Source Name (e.g. Sports IPTV)" }
        val srvIn = EditText(this).apply { hint = "http://panel.example.com:8080" }
        val userIn = EditText(this).apply { hint = "Username" }
        val passIn = EditText(this).apply {
            hint = "Password"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
        }
        box.addView(nameIn); box.addView(srvIn); box.addView(userIn); box.addView(passIn)

        AlertDialog.Builder(this)
            .setTitle("Import Xtream Codes Account")
            .setView(box)
            .setPositiveButton("Import") { _, _ ->
                val srv = srvIn.text.toString().trim()
                val usr = userIn.text.toString().trim()
                val pwd = passIn.text.toString()
                val name = nameIn.text.toString().trim().ifEmpty { "Xtream IPTV" }
                if (srv.isNotEmpty() && usr.isNotEmpty()) {
                    uiScope.launch {
                        try {
                            val sum = catalog.importXtreamAccount(name = name, serverUrl = srv, username = usr, password = pwd)
                            sum.epgUrl?.let { catalog.syncEpgUrl(it) }
                            reloadCatalogAndUi()
                        } catch (t: Throwable) {
                            Toast.makeText(this@MainActivity, t.message ?: "Xtream import failed", Toast.LENGTH_LONG).show()
                        }
                    }
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun showLanDropDialog() {
        val server = lanServer ?: LanDropServer { form ->
            uiScope.launch {
                try {
                    if (form["mode"] == "xtream") {
                        val sum = catalog.importXtreamAccount(
                            name = form["name"]?.ifBlank { "LAN Xtream" } ?: "LAN Xtream",
                            serverUrl = form["server"] ?: "",
                            username = form["username"] ?: "",
                            password = form["password"] ?: ""
                        )
                        sum.epgUrl?.let { catalog.syncEpgUrl(it) }
                    } else {
                        val sum = catalog.importPlaylistUrl(
                            name = form["name"]?.ifBlank { "LAN M3U8" } ?: "LAN M3U8",
                            url = form["url"] ?: ""
                        )
                        val epg = form["epg"]?.ifBlank { sum.epgUrl ?: "" } ?: ""
                        if (epg.isNotEmpty()) catalog.syncEpgUrl(epg)
                    }
                    reloadCatalogAndUi()
                    Toast.makeText(this@MainActivity, "LAN Playlist Imported!", Toast.LENGTH_SHORT).show()
                } catch (t: Throwable) {
                    Toast.makeText(this@MainActivity, t.message ?: "LAN import error", Toast.LENGTH_LONG).show()
                }
            }
        }.also {
            it.start()
            lanServer = it
        }

        AlertDialog.Builder(this)
            .setTitle("LAN Web Drop Active")
            .setMessage("Open this URL on any phone or laptop connected to the same Wi-Fi:\n\n${server.listeningUrl}")
            .setPositiveButton("Done") { _, _ ->
                server.stop()
                lanServer = null
            }
            .setOnDismissListener {
                server.stop()
                if (lanServer === server) lanServer = null
            }
            .show()
    }

    private fun showEpgScheduleDialog() {
        val ch = player.currentChannel
        if (ch == null) {
            Toast.makeText(this, "Select a Live TV channel first to view its EPG & Catch-up archive", Toast.LENGTH_SHORT).show()
            return
        }
        val progs: List<ChannelProgrammeRecord> = catalog.listChannelProgrammes(ch.id, ch.catchupDays.coerceAtLeast(2))
        if (progs.isEmpty()) {
            Toast.makeText(this, "No XMLTV guide programmes matched ${ch.name}", Toast.LENGTH_SHORT).show()
            return
        }
        val fmt = SimpleDateFormat("EEE HH:mm", Locale.getDefault())
        val labels = progs.map { p ->
            val tag = when {
                p.isLive -> " [LIVE]"
                p.catchupUrl != null -> " [CATCH-UP ↺]"
                else -> ""
            }
            "${fmt.format(Date(p.startTs * 1000L))} · ${p.title}$tag"
        }.toTypedArray()

        AlertDialog.Builder(this)
            .setTitle("${ch.name} — Guide & Catch-up")
            .setItems(labels) { _, idx ->
                val p = progs[idx]
                if (p.catchupUrl != null) {
                    // Route archived catch-up video replay into the dedicated Video tab with VOD controls
                    openVideoInDedicatedTab(
                        title = "${ch.name} · ${p.title}",
                        url = p.catchupUrl,
                        mediaItemId = null,
                        startPosMs = 0L
                    )
                } else if (p.isLive) {
                    playChannel(ch, hideWorkspaceOnSelect = isTelevision)
                }
            }
            .setNegativeButton("Close", null)
            .show()
    }

    // MARK: - Decode Switch, HDR, Audio Track, M3U8 Resolution & Subtitles Dialogs

    private fun showAudioHdrSubtitleDialog() {
        val t = player.stats
        val activeHdr = t.hdrBadge.ifEmpty { "SDR" }
        val subStatus = if (player.subtitlesEnabled) "ON" else "OFF"
        val resLabel = if (player.hlsMaxHeight <= 0) "Auto" else "${player.hlsMaxHeight}p"

        val options = arrayOf(
            "M3U8 / HLS Resolution: $resLabel",
            "Video Decode: ${player.decodeMode.uppercase(Locale.US)} (Active: ${t.decodeBadge})",
            "HDR Preference: ${player.hdrPreference} (Active: $activeHdr)",
            "Audio Track (${t.audioSummary})",
            "Subtitles: $subStatus · Delay ${player.subtitleDelayMs} ms · ${(subtitleScale * 100).toInt()}%"
        )
        AlertDialog.Builder(this)
            .setTitle("Resolution, Video, Audio, HDR & Subtitles")
            .setItems(options) { _, which ->
                when (which) {
                    0 -> showHlsResolutionPickerDialog()
                    1 -> showDecodeModePicker()
                    2 -> showHdrModePicker()
                    3 -> showAudioTrackPicker()
                    4 -> showSubtitleOptionsDialog()
                }
            }
            .setNegativeButton("Close", null)
            .show()
    }

    private fun showDecodeModePicker() {
        val modes = listOf(
            "auto" to "Auto (Hardware MediaCodec -> Software Fallback)",
            "hardware" to "Hardware Decode Only (GPU / SoC MediaCodec)",
            "software" to "Software Decode (CPU c2.android / OMX.google)"
        )
        val labels = modes.map { (code, label) ->
            if (player.decodeMode.equals(code, ignoreCase = true)) "✓ $label" else label
        }.toTypedArray()

        AlertDialog.Builder(this)
            .setTitle("Hardware / Software Video Decoding")
            .setItems(labels) { _, idx ->
                val chosen = modes[idx].first
                player.decodeMode = chosen
                persistSettingsPatch("decodeMode" to chosen)
                player.currentChannel?.let { ch ->
                    player.playChannel(ch, catalog.getStreams(ch.id), routeIndex = player.activeRouteIdx)
                }
                if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
                Toast.makeText(this, "Decode Mode: ${modes[idx].second}", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun showHdrModePicker() {
        val modes = listOf(
            "auto" to "Auto HDR (Dolby Vision / HDR10+ / HDR10 / HLG)",
            "dolby_vision" to "Prefer Dolby Vision",
            "hdr10" to "Prefer HDR10 / HDR10+ (PQ)",
            "hlg" to "Prefer Broadcast HLG",
            "sdr" to "Force SDR"
        )
        val labels = modes.map { (code, label) ->
            if (player.hdrPreference.equals(code, ignoreCase = true)) "✓ $label" else label
        }.toTypedArray()

        AlertDialog.Builder(this)
            .setTitle("HDR Output & HLS Variant Preference")
            .setItems(labels) { _, idx ->
                val chosenCode = modes[idx].first
                player.hdrPreference = chosenCode
                persistSettingsPatch("hdrPreference" to chosenCode)
                player.currentChannel?.let { ch ->
                    player.playChannel(ch, catalog.getStreams(ch.id), routeIndex = player.activeRouteIdx)
                }
                if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
                Toast.makeText(this, "HDR Mode: ${modes[idx].second}", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun showAudioTrackPicker() {
        val root = runCatching { JSONObject(player.getAudioTracksJson()) }.getOrNull()
        val tracksArr = root?.optJSONArray("tracks")
        if (tracksArr == null || tracksArr.length() == 0) {
            Toast.makeText(this, "Using primary stream audio track", Toast.LENGTH_SHORT).show()
            return
        }
        val labels = Array(tracksArr.length()) { i ->
            val tr = tracksArr.optJSONObject(i)
            val codecName = tr?.optString("codecName", "Audio") ?: "Audio"
            val lang = tr?.optString("language", "")?.ifBlank { "UND" }?.uppercase(Locale.US) ?: "UND"
            val pid = tr?.optInt("pid", 0) ?: 0
            val sel = if (tr?.optBoolean("selected", false) == true) "✓ " else ""
            "${sel}Track ${i + 1}: $lang · $codecName (PID $pid)"
        }

        AlertDialog.Builder(this)
            .setTitle("Select Audio Track")
            .setItems(labels) { _, idx ->
                if (player.selectAudioTrack(idx)) {
                    Toast.makeText(this, "Switched to ${labels[idx].removePrefix("✓ ")}", Toast.LENGTH_SHORT).show()
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun showSubtitleOptionsDialog() {
        val root = runCatching { JSONObject(player.getSubtitleTracksJson()) }.getOrNull()
        val tracksArr = root?.optJSONArray("tracks")
        val selectedIdx = root?.optInt("selectedIndex", if (player.subtitlesEnabled) 0 else -1) ?: -1

        val entries = ArrayList<Pair<String, () -> Unit>>()
        val offPrefix = if (!player.subtitlesEnabled || selectedIdx < 0) "✓ " else ""
        entries.add("${offPrefix}Disable Subtitles" to {
            player.selectSubtitleTrack(-1)
            persistSettingsPatch("subtitlesEnabled" to false)
            if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
        })

        if (tracksArr != null && tracksArr.length() > 0) {
            for (i in 0 until tracksArr.length()) {
                val tr = tracksArr.optJSONObject(i) ?: continue
                val label = tr.optString("label", "Subtitle ${i + 1}")
                val fmt = tr.optString("format", "sub").uppercase(Locale.US)
                val lang = tr.optString("language", "").takeIf { it.isNotBlank() }?.uppercase(Locale.US)
                val mark = if (player.subtitlesEnabled && selectedIdx == i) "✓ " else ""
                val title = buildString {
                    append(mark)
                    append("Track ${i + 1}: $label [$fmt]")
                    if (lang != null) append(" · $lang")
                }
                entries.add(title to {
                    player.selectSubtitleTrack(i)
                    persistSettingsPatch("subtitlesEnabled" to true)
                    if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
                })
            }
        } else {
            val autoPrefix = if (player.subtitlesEnabled) "✓ " else ""
            entries.add("${autoPrefix}Enable Auto Captions (CEA-608 / Teletext / HLS WebVTT)" to {
                player.selectSubtitleTrack(0)
                persistSettingsPatch("subtitlesEnabled" to true)
                if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
            })
        }

        entries.add("Subtitle Timing: -250 ms (Current: ${player.subtitleDelayMs} ms)" to {
            val next = player.subtitleDelayMs - 250
            player.updateSubtitleDelay(next)
            persistSettingsPatch("subtitleDelayMs" to next)
        })
        entries.add("Subtitle Timing: +250 ms (Current: ${player.subtitleDelayMs} ms)" to {
            val next = player.subtitleDelayMs + 250
            player.updateSubtitleDelay(next)
            persistSettingsPatch("subtitleDelayMs" to next)
        })
        for ((sc, lbl) in listOf(0.85f to "85%", 1.0f to "100%", 1.25f to "125%", 1.5f to "150%")) {
            val mark = if (abs(subtitleScale - sc) < 0.05f) "✓ " else ""
            entries.add("${mark}Font Size: $lbl" to {
                subtitleScale = sc
                applySubtitleOverlayStyle()
                persistSettingsPatch("subtitleScale" to sc.toDouble())
            })
        }

        val colors = listOf(
            "#FFFFFF" to "White",
            "#FACC15" to "Yellow",
            "#38BDF8" to "Cyan",
            "#4ADE80" to "Green",
            "#FB923C" to "Amber",
            "#F472B6" to "Pink"
        )
        val curColorName = colors.firstOrNull { it.first.equals(subtitleColor, ignoreCase = true) }?.second ?: subtitleColor
        entries.add("Subtitle Color: $curColorName (tap to cycle)" to {
            val idx = colors.indexOfFirst { it.first.equals(subtitleColor, ignoreCase = true) }
            val next = colors[(idx + 1) % colors.size]
            subtitleColor = next.first
            applySubtitleOverlayStyle()
            persistSettingsPatch("subtitleColor" to next.first)
        })

        val styles = listOf("boxed" to "Boxed", "outline" to "Outline", "shadow" to "Drop Shadow", "cinema" to "Cinema Bar")
        val curStyleName = styles.firstOrNull { it.first.equals(subtitleStyle, ignoreCase = true) }?.second ?: subtitleStyle
        entries.add("Subtitle Style: $curStyleName (tap to cycle)" to {
            val idx = styles.indexOfFirst { it.first.equals(subtitleStyle, ignoreCase = true) }
            val next = styles[(idx + 1) % styles.size]
            subtitleStyle = next.first
            applySubtitleOverlayStyle()
            persistSettingsPatch("subtitleStyle" to next.first)
        })

        AlertDialog.Builder(this)
            .setTitle("Subtitle Tracks, Sync & Styling")
            .setItems(entries.map { it.first }.toTypedArray()) { _, idx ->
                entries.getOrNull(idx)?.second?.invoke()
            }
            .setNegativeButton("Close", null)
            .show()
    }

    // MARK: - DLNA / Google Cast / AirPlay LAN Discovery & Remote Casting

    private fun showCastDialog() {
        Toast.makeText(this, "Scanning LAN for DLNA, Google Cast & AirPlay receivers…", Toast.LENGTH_SHORT).show()
        uiScope.launch {
            val discovered = withContext(Dispatchers.IO) {
                val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
                val lock = runCatching {
                    wm?.createMulticastLock("ferrite-cast-scan")?.apply {
                        setReferenceCounted(false)
                        acquire()
                    }
                }.getOrNull()
                try {
                    runCatching { catalog.discoverCastDevices(1300) }.getOrNull()
                } finally {
                    runCatching { if (lock?.isHeld == true) lock.release() }
                }
            }

            val devices = discovered?.first ?: emptyList()
            val session = discovered?.second
            val items = ArrayList<Pair<String, () -> Unit>>()
            if (session?.active == true) {
                val targetName = session.deviceName ?: "Remote Receiver"
                items.add("Pause / Resume on $targetName" to {
                    val act = if (session.isPlaying) "pause" else "play"
                    uiScope.launch(Dispatchers.IO) { runCatching { catalog.controlCasting(act) } }
                })
                items.add("Stop Casting ($targetName)" to {
                    uiScope.launch {
                        withContext(Dispatchers.IO) { runCatching { catalog.controlCasting("stop") } }
                        Toast.makeText(this@MainActivity, "Stopped remote cast session", Toast.LENGTH_SHORT).show()
                    }
                })
            }

            for (dev in devices) {
                items.add("Cast to ${dev.name} [${dev.protocolName} · ${dev.host}:${dev.port}]" to {
                    castActiveStreamTo(dev)
                })
            }

            items.add("+ Add Manual Receiver (DLNA / AirPlay / Google Cast)" to {
                showManualCastReceiverDialog()
            })

            val title = if (session?.active == true) {
                "Cast Active: ${session.deviceName}"
            } else {
                "Cast Stream (${devices.size} LAN Receivers)"
            }

            AlertDialog.Builder(this@MainActivity)
                .setTitle(title)
                .setItems(items.map { it.first }.toTypedArray()) { _, idx ->
                    items.getOrNull(idx)?.second?.invoke()
                }
                .setNegativeButton("Close", null)
                .show()
        }
    }

    private fun castActiveStreamTo(dev: CastDeviceRecord) {
        val ch = player.currentChannel
        val url = player.currentMediaUrl ?: player.routes.getOrNull(player.activeRouteIdx)?.url ?: ch?.activeUrl
        val title = player.currentMediaTitle ?: ch?.name
        if (url.isNullOrBlank() || title.isNullOrBlank()) {
            Toast.makeText(this, "Start playing a Live TV channel or Video first to cast it", Toast.LENGTH_SHORT).show()
            return
        }
        uiScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { catalog.startCasting(dev.id, url, title, ch?.logoUrl) }
            }
            res.onSuccess {
                Toast.makeText(this@MainActivity, "Casting $title to ${dev.name} (${dev.protocolName})", Toast.LENGTH_LONG).show()
            }.onFailure { err ->
                Toast.makeText(this@MainActivity, err.message ?: "Cast launch failed", Toast.LENGTH_LONG).show()
            }
        }
    }

    private fun showManualCastReceiverDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(4))
        }
        val nameIn = EditText(this).apply { hint = "Receiver Name (e.g. Bedroom TV)" }
        val protoIn = EditText(this).apply {
            hint = "Protocol: dlna, airplay, or google_cast"
            setText("dlna")
        }
        val endpointIn = EditText(this).apply { hint = "192.168.1.50:8008 or http://192.168.1.40:1400/desc.xml" }
        box.addView(nameIn); box.addView(protoIn); box.addView(endpointIn)

        AlertDialog.Builder(this)
            .setTitle("Add Manual Cast Receiver")
            .setView(box)
            .setPositiveButton("Save & Cast") { _, _ ->
                val name = nameIn.text.toString().trim().ifEmpty { "Manual TV" }
                val proto = protoIn.text.toString().trim().ifEmpty { "dlna" }
                val ep = endpointIn.text.toString().trim()
                if (ep.isNotEmpty()) {
                    uiScope.launch {
                        val added = withContext(Dispatchers.IO) {
                            runCatching { catalog.addManualCastDevice(name, proto, ep) }
                        }
                        added.onSuccess { dev ->
                            if (player.currentChannel != null || player.currentMediaUrl != null) {
                                castActiveStreamTo(dev)
                            } else {
                                Toast.makeText(this@MainActivity, "Added ${dev.name}", Toast.LENGTH_SHORT).show()
                            }
                        }.onFailure { err ->
                            Toast.makeText(this@MainActivity, err.message ?: "Invalid endpoint", Toast.LENGTH_LONG).show()
                        }
                    }
                }
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    // MARK: - IPv4 / IPv6 Stack, Smart Routing & HTTP/SOCKS5 Proxy Configuration

    private fun showNetworkProxyDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(14), dp(20), dp(8))
        }

        val ipModes = listOf(
            "auto" to "Dual-Stack Happy Eyeballs (Auto)",
            "prefer_ipv6" to "Prefer IPv6 -> IPv4 Fallback",
            "prefer_ipv4" to "Prefer IPv4 -> IPv6 Fallback",
            "ipv4_only" to "IPv4 Only",
            "ipv6_only" to "IPv6 Only"
        )
        var selectedIpMode = player.ipStackMode

        val ipBtn = Button(this).apply {
            isAllCaps = false
            val lbl = ipModes.firstOrNull { it.first == selectedIpMode }?.second ?: selectedIpMode
            text = "IP Stack: $lbl"
            setOnClickListener {
                val curIdx = ipModes.indexOfFirst { it.first == selectedIpMode }
                val next = ipModes[(curIdx + 1) % ipModes.size]
                selectedIpMode = next.first
                text = "IP Stack: ${next.second}"
            }
        }

        val smartRouteCheck = CheckBox(this).apply {
            text = "Smart Multi-Route Latency Probing & Auto-Failover"
            isChecked = player.smartRoutingEnabled
        }

        val proxyModes = listOf(
            "off" to "Direct (Proxy Off)",
            "smart" to "Smart Split Proxy (Auto Geo-Unblock)",
            "all" to "Route All Traffic via Proxy"
        )
        var selectedProxyMode = player.proxyMode

        val proxyModeBtn = Button(this).apply {
            isAllCaps = false
            val lbl = proxyModes.firstOrNull { it.first == selectedProxyMode }?.second ?: selectedProxyMode
            text = "Proxy Mode: $lbl"
            setOnClickListener {
                val curIdx = proxyModes.indexOfFirst { it.first == selectedProxyMode }
                val next = proxyModes[(curIdx + 1) % proxyModes.size]
                selectedProxyMode = next.first
                text = "Proxy Mode: ${next.second}"
            }
        }

        val proxyUrlIn = EditText(this).apply {
            hint = "Proxy URL (http://host:8080 or socks5://host:1080)"
            setText(player.proxyUrl)
            setSingleLine(true)
        }

        box.addView(ipBtn)
        box.addView(smartRouteCheck)
        box.addView(proxyModeBtn)
        box.addView(proxyUrlIn)

        AlertDialog.Builder(this)
            .setTitle("IPv4/IPv6 Stack, Smart Routing & Proxy")
            .setView(box)
            .setPositiveButton("Save & Apply") { _, _ ->
                val pUrl = proxyUrlIn.text.toString().trim()
                val smartOn = smartRouteCheck.isChecked
                player.ipStackMode = selectedIpMode
                player.smartRoutingEnabled = smartOn
                player.proxyMode = selectedProxyMode
                player.proxyUrl = pUrl

                persistSettingsPatch(
                    "ipStackMode" to selectedIpMode,
                    "smartRoutingEnabled" to smartOn,
                    "proxyMode" to selectedProxyMode,
                    "proxyUrl" to pUrl
                )
                player.currentChannel?.let { ch ->
                    player.playChannel(ch, catalog.getStreams(ch.id))
                }
                if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
                Toast.makeText(
                    this,
                    "Applied ${selectedIpMode.uppercase(Locale.US)} · Proxy ${selectedProxyMode.uppercase(Locale.US)}",
                    Toast.LENGTH_SHORT
                ).show()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    // MARK: - Embedded Model Context Protocol (MCP) Server & Command Loop

    private fun showMcpServerDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(14), dp(20), dp(8))
        }

        val st0 = runCatching { catalog.getRawSettingsJson() }.getOrNull() ?: JSONObject()
        var currentToken = st0.optString("mcpAuthToken", "")
        var authEnabled = st0.optBoolean("mcpAuthEnabled", false)

        val statusLabel = TextView(this).apply {
            textSize = 13f
            typeface = Typeface.MONOSPACE
        }

        fun refreshLabels() {
            val epLine = if (catalog.isMcpRunning) {
                "Active Endpoint:\n${catalog.mcpEndpointUrl}"
            } else {
                "Status: Stopped (port $mcpConfiguredPort)"
            }
            val authLine = if (authEnabled || mcpAllowLan) {
                "\nBearer Auth: REQUIRED\nToken: ${maskSecretToken(currentToken)}"
            } else {
                "\nBearer Auth: Optional (loopback only)"
            }
            statusLabel.text = epLine + authLine
        }
        refreshLabels()

        val enableCheck = CheckBox(this).apply {
            text = "Enable MCP Server (:$mcpConfiguredPort)"
            isChecked = catalog.isMcpRunning
        }

        val authCheck = CheckBox(this).apply {
            text = "Require Bearer Token Auth"
            isChecked = authEnabled || mcpAllowLan
            isEnabled = !mcpAllowLan
        }

        val lanCheck = CheckBox(this).apply {
            text = "Allow LAN Connections (Requires Bearer Auth)"
            isChecked = mcpAllowLan
        }

        enableCheck.setOnCheckedChangeListener { _, checked ->
            mcpAllowLan = lanCheck.isChecked
            setMcpServerEnabled(checked, persist = true)
            currentToken = runCatching { catalog.getRawSettingsJson().optString("mcpAuthToken", currentToken) }.getOrDefault(currentToken)
            refreshLabels()
            if (activeTab == WorkspaceTab.SETTINGS) refreshSettingsPane()
        }

        authCheck.setOnCheckedChangeListener { _, reqAuth ->
            authEnabled = reqAuth
            persistSettingsPatch("mcpAuthEnabled" to reqAuth)
            currentToken = runCatching { catalog.getRawSettingsJson().optString("mcpAuthToken", currentToken) }.getOrDefault(currentToken)
            refreshLabels()
        }

        lanCheck.setOnCheckedChangeListener { _, allowLan ->
            mcpAllowLan = allowLan
            authCheck.isEnabled = !allowLan
            if (allowLan) authCheck.isChecked = true
            persistSettingsPatch("mcpAllowLan" to allowLan)
            currentToken = runCatching { catalog.getRawSettingsJson().optString("mcpAuthToken", currentToken) }.getOrDefault(currentToken)
            if (catalog.isMcpRunning) {
                setMcpServerEnabled(true, persist = true)
            }
            refreshLabels()
        }

        box.addView(enableCheck)
        box.addView(authCheck)
        box.addView(lanCheck)
        box.addView(statusLabel)

        AlertDialog.Builder(this)
            .setTitle("MCP Server & Opt-In Auth")
            .setView(box)
            .setNeutralButton("Copy Token / URL") { _, _ ->
                val isSensitive = (authEnabled || mcpAllowLan) && currentToken.isNotEmpty()
                val clipVal = if (isSensitive) {
                    "URL: ${catalog.mcpEndpointUrl}\nAuthorization: Bearer $currentToken"
                } else {
                    catalog.mcpEndpointUrl
                }
                val clip = ClipData.newPlainText("Ferrite MCP", clipVal)
                if (isSensitive && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    clip.description.extras = android.os.PersistableBundle().apply {
                        putBoolean(android.content.ClipDescription.EXTRA_IS_SENSITIVE, true)
                    }
                }
                val cb = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cb?.setPrimaryClip(clip)
                Toast.makeText(this, "Copied MCP details", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Rotate Token") { _, _ ->
                persistSettingsPatch("regenerateMcpAuthToken" to true)
                Toast.makeText(this, "Rotated MCP Bearer token", Toast.LENGTH_SHORT).show()
            }
            .setPositiveButton("Done", null)
            .show()
    }

    private fun setMcpServerEnabled(enabled: Boolean, persist: Boolean) {
        mainHandler.removeCallbacks(mcpPollRunnable)
        if (enabled) {
            val ok = catalog.startMcpServer(port = mcpConfiguredPort, allowLan = mcpAllowLan)
            if (ok) {
                if (persist) {
                    persistSettingsPatch("mcpEnabled" to true, "mcpAllowLan" to mcpAllowLan)
                }
                pushMcpStatus()
                mainHandler.postDelayed(mcpPollRunnable, 250L)
            } else {
                Toast.makeText(this, "Failed to bind MCP server on port $mcpConfiguredPort", Toast.LENGTH_LONG).show()
            }
        } else {
            catalog.stopMcpServer()
            if (persist) {
                persistSettingsPatch("mcpEnabled" to false)
            }
        }
    }

    private fun pushMcpStatus() {
        if (!catalog.isMcpRunning) return
        val ch = player.currentChannel
        val t = player.stats
        val status = JSONObject().apply {
            put("isPlaying", player.isPlaying)
            put("isMuted", player.isMuted)
            put("volume", player.volumeLevel.toDouble())
            put(
                "enginePreference",
                when (player.engineMode) {
                    HybridAndroidPlayer.EngineMode.FORCE_RUST -> "rust"
                    HybridAndroidPlayer.EngineMode.FORCE_EXOPLAYER -> "native_fallback"
                    HybridAndroidPlayer.EngineMode.AUTO_HYBRID -> "auto"
                }
            )
            put("hdrPreference", player.hdrPreference)
            put("decodeMode", player.decodeMode)
            put("hlsMaxHeight", player.hlsMaxHeight)
            put("playbackSpeed", player.playbackSpeed.toDouble())
            put("workspaceTab", activeTab.name.lowercase(Locale.US))
            put("isVodSession", player.isVodSession)
            put("positionMs", t.positionMs)
            put("durationMs", t.durationMs)
            put("incomingCodec", t.incomingCodec)
            put("playbackFormat", t.playbackFormat)
            put("backgroundPlayOffscreen", player.backgroundPlayOffscreen)
            put("subtitlesEnabled", player.subtitlesEnabled)
            put("subtitleTrackIndex", player.selectedSubtitleTrackIndex)
            put("subtitleDelayMs", player.subtitleDelayMs)
            put("ipStackMode", player.ipStackMode)
            put("smartRoutingEnabled", player.smartRoutingEnabled)
            put("proxyMode", player.proxyMode)
            put("activeEngine", t.engineName)
            put("multiViewEnabled", false)
            put("focusedSlot", 0)
            put("showDiagnosticsHud", showStatsPane)
            put("showEpg", isWorkspaceVisible)
            put("currentChannelId", ch?.id ?: JSONObject.NULL)
            put("currentChannelName", ch?.name ?: player.currentMediaTitle ?: JSONObject.NULL)
            put("currentGroupName", ch?.groupName ?: if (player.isVodSession) "Video" else JSONObject.NULL)
            put("currentStreamUrl", player.currentMediaUrl ?: ch?.activeUrl ?: JSONObject.NULL)
            put("activeRouteIndex", player.activeRouteIdx)
            put("bitrateMbps", t.bitrateMbps)
            if (t.width > 0 && t.height > 0) {
                put("resolution", "${t.width}x${t.height}")
            }
            if (t.hdrBadge.isNotEmpty()) {
                put("hdrFormat", t.hdrBadge)
            }
            if (t.audioSummary != "—") {
                put("audioCodec", t.audioSummary)
            }
            put("audioTrackIndex", player.selectedAudioTrackIndex)
        }
        catalog.updateMcpStatus(status.toString())
    }

    private fun drainMcpCommands() {
        val arr = runCatching { catalog.pollMcpCommands() }.getOrNull() ?: return
        for (i in 0 until arr.length()) {
            val obj = arr.optJSONObject(i) ?: continue
            when (obj.optString("cmd")) {
                "play_channel" -> {
                    val cid = obj.optLong("channelId", 0L)
                    if (cid > 0L) {
                        val routeIdx = if (obj.has("routeIndex") && !obj.isNull("routeIndex")) obj.optInt("routeIndex") else null
                        val found = channels.firstOrNull { it.id == cid }
                            ?: catalog.listChannels().firstOrNull { it.id == cid }
                        if (found != null) {
                            switchWorkspaceTab(WorkspaceTab.LIVE_TV)
                            player.playChannel(found, catalog.getStreams(found.id), routeIndex = routeIdx)
                        }
                    }
                }
                "play_media_item" -> {
                    val mid = obj.optLong("itemId", 0L)
                    val items = catalog.listMediaItems(limit = 250)
                    for (j in 0 until items.length()) {
                        val m = items.optJSONObject(j) ?: continue
                        if (m.optLong("id") == mid) {
                            openVideoInDedicatedTab(
                                title = m.optString("cleanTitle").ifBlank { m.optString("title", "Video") },
                                url = m.optString("streamUrl"),
                                mediaItemId = mid,
                                startPosMs = m.optLong("positionMs", 0L)
                            )
                            break
                        }
                    }
                }
                "playback_control" -> {
                    when (obj.optString("action")) {
                        "play" -> if (!player.isPlaying) player.togglePlayPause()
                        "pause" -> if (player.isPlaying) player.togglePlayPause()
                        "toggle_play_pause" -> player.togglePlayPause()
                        "stop" -> player.stop()
                        "seek_forward_10s" -> player.seekRelative(10_000L)
                        "seek_backward_10s" -> player.seekRelative(-10_000L)
                        "next_channel" -> zapRelative(1)
                        "previous_channel" -> zapRelative(-1)
                        "return_to_live" -> player.currentChannel?.let { playChannel(it, hideWorkspaceOnSelect = false) }
                        "toggle_pip" -> enterPip()
                    }
                    syncVodTransportButtons()
                }
                "seek_ms" -> {
                    val pos = obj.optLong("positionMs", -1L)
                    if (pos >= 0L) player.seekTo(pos)
                }
                "set_playback_speed" -> {
                    val spd = obj.optDouble("speed", 1.0).toFloat()
                    player.updatePlaybackSpeed(spd)
                    syncVodTransportButtons()
                }
                "set_hls_resolution" -> {
                    val maxH = obj.optInt("maxHeight", 0).coerceAtLeast(0)
                    player.applyHlsMaxHeight(maxH)
                    persistSettingsPatch("hlsMaxHeight" to maxH)
                    syncVodTransportButtons()
                }
                "set_audio" -> {
                    if (obj.has("volume") && !obj.isNull("volume")) {
                        player.volumeLevel = obj.optDouble("volume", 1.0).toFloat()
                    }
                    if (obj.has("muted") && !obj.isNull("muted")) {
                        player.isMuted = obj.optBoolean("muted")
                    }
                }
                "set_options" -> {
                    var requiresRestart = false
                    if (obj.has("enginePreference") && !obj.isNull("enginePreference")) {
                        player.engineMode = engineModeFromPreference(obj.optString("enginePreference"))
                        requiresRestart = true
                    }
                    if (obj.has("hdrPreference") && !obj.isNull("hdrPreference")) {
                        val hdrPref = obj.optString("hdrPreference", "auto").lowercase(Locale.US)
                        if (hdrPref.isNotEmpty() && hdrPref != player.hdrPreference) {
                            player.hdrPreference = hdrPref
                            persistSettingsPatch("hdrPreference" to hdrPref)
                            requiresRestart = true
                        }
                    }
                    if (obj.has("decodeMode") && !obj.isNull("decodeMode")) {
                        val dec = obj.optString("decodeMode", "auto").lowercase(Locale.US)
                        if (dec.isNotEmpty() && dec != player.decodeMode) {
                            player.decodeMode = dec
                            persistSettingsPatch("decodeMode" to dec)
                            requiresRestart = true
                        }
                    }
                    if (obj.has("hlsMaxHeight") && !obj.isNull("hlsMaxHeight")) {
                        val maxH = obj.optInt("hlsMaxHeight", 0).coerceAtLeast(0)
                        player.applyHlsMaxHeight(maxH)
                        persistSettingsPatch("hlsMaxHeight" to maxH)
                    }
                    if (obj.has("backgroundPlayOffscreen") && !obj.isNull("backgroundPlayOffscreen")) {
                        val bg = obj.optBoolean("backgroundPlayOffscreen", true)
                        player.backgroundPlayOffscreen = bg
                        persistSettingsPatch("backgroundPlayOffscreen" to bg)
                    }
                    if (obj.has("subtitlesEnabled") && !obj.isNull("subtitlesEnabled")) {
                        val subOn = obj.optBoolean("subtitlesEnabled", true)
                        player.setSubtitlesActive(subOn)
                        persistSettingsPatch("subtitlesEnabled" to subOn)
                    }
                    if (obj.has("subtitleTrackIndex") && !obj.isNull("subtitleTrackIndex")) {
                        player.selectSubtitleTrack(obj.optInt("subtitleTrackIndex", -1))
                    }
                    if (obj.has("subtitleDelayMs") && !obj.isNull("subtitleDelayMs")) {
                        val d = obj.optInt("subtitleDelayMs", 0)
                        player.updateSubtitleDelay(d)
                        persistSettingsPatch("subtitleDelayMs" to d)
                    }
                    if (obj.has("audioTrackIndex") && !obj.isNull("audioTrackIndex")) {
                        player.selectAudioTrack(obj.optInt("audioTrackIndex", 0).coerceAtLeast(0))
                    }
                    if (obj.has("routeIndex") && !obj.isNull("routeIndex")) {
                        val rIdx = obj.optInt("routeIndex", 0)
                        player.currentChannel?.let { ch ->
                            player.playChannel(ch, catalog.getStreams(ch.id), routeIndex = rIdx)
                        }
                        requiresRestart = false
                    }
                    if (requiresRestart) {
                        player.currentChannel?.let { ch ->
                            player.playChannel(ch, catalog.getStreams(ch.id), routeIndex = player.activeRouteIdx)
                        }
                    }
                    if (obj.has("showDiagnosticsHud") && !obj.isNull("showDiagnosticsHud")) {
                        showStatsPane = obj.optBoolean("showDiagnosticsHud")
                        renderStatisticsAndVodUi(player.stats, null)
                    }
                    if (obj.has("showEpg") && !obj.isNull("showEpg")) {
                        val wantVisible = obj.optBoolean("showEpg")
                        if (wantVisible != isWorkspaceVisible) toggleWorkspaceVisibility()
                    }
                }
                "play_catchup" -> {
                    val cid = obj.optLong("channelId", 0L)
                    val cuUrl = obj.optString("catchupUrl", "")
                    val title = obj.optString("title", "Catch-up Replay")
                    if (cuUrl.isNotEmpty()) {
                        val chName = channels.firstOrNull { it.id == cid }?.name
                        openVideoInDedicatedTab(
                            title = if (chName != null) "$chName · $title" else title,
                            url = cuUrl
                        )
                    }
                }
                "import_m3u_url" -> {
                    val url = obj.optString("url", "")
                    val name = obj.optString("name", "MCP Playlist").ifEmpty { "MCP Playlist" }
                    val epg = if (obj.isNull("epgUrl")) "" else obj.optString("epgUrl", "")
                    if (url.isNotEmpty()) {
                        uiScope.launch {
                            runCatching {
                                val sum = catalog.importPlaylistUrl(name = name, url = url)
                                val targetEpg = epg.ifEmpty { sum.epgUrl ?: "" }
                                if (targetEpg.isNotEmpty()) catalog.syncEpgUrl(targetEpg)
                                reloadCatalogAndUi()
                            }
                        }
                    }
                }
                "import_xtream" -> {
                    val srv = obj.optString("serverUrl", "")
                    val usr = obj.optString("username", "")
                    val pwd = obj.optString("password", "")
                    val name = obj.optString("name", "Xtream IPTV").ifEmpty { "Xtream IPTV" }
                    if (srv.isNotEmpty() && usr.isNotEmpty()) {
                        uiScope.launch {
                            runCatching {
                                val sum = catalog.importXtreamAccount(name = name, serverUrl = srv, username = usr, password = pwd)
                                sum.epgUrl?.let { catalog.syncEpgUrl(it) }
                                reloadCatalogAndUi()
                            }
                        }
                    }
                }
                "sync_epg_url" -> {
                    val url = obj.optString("url", "")
                    if (url.isNotEmpty()) {
                        uiScope.launch {
                            runCatching {
                                catalog.syncEpgUrl(url)
                                reloadCatalogAndUi()
                            }
                        }
                    }
                }
                "reload_catalog" -> {
                    reloadCatalogAndUi()
                    refreshLibraryPane()
                }
                "apply_settings" -> {
                    applyPersistedSettingsToRuntime()
                    syncVodTransportButtons()
                }
            }
        }
    }

    // MARK: - Material 3 Expressive Component Helpers

    private fun makeExpressivePillButton(title: String, filled: Boolean, onClick: () -> Unit): Button =
        Button(this).apply {
            text = title
            textSize = 12f
            isAllCaps = false
            typeface = if (filled) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            setTextColor(if (filled) palette.onPrimary else palette.onSecondaryContainer)
            setPadding(dp(14), dp(6), dp(14), dp(6))
            minWidth = 0
            minimumWidth = 0
            minHeight = 0
            minimumHeight = 0
            background = expressiveSurfaceDrawable(
                if (filled) palette.primary else palette.secondaryContainer,
                if (filled) Color.TRANSPARENT else palette.outlineVariant,
                dp(999)
            )
            setOnClickListener {
                animate().scaleX(0.95f).scaleY(0.95f).setDuration(75L).withEndAction {
                    animate().scaleX(1f).scaleY(1f).setInterpolator(springInterpolator).setDuration(140L).start()
                }.start()
                onClick()
            }
        }

    private fun makeDestructivePillButton(title: String, onClick: () -> Unit): Button =
        Button(this).apply {
            text = title
            textSize = 12f
            isAllCaps = false
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(palette.onErrorContainer)
            setPadding(dp(14), dp(6), dp(14), dp(6))
            minWidth = 0
            minimumWidth = 0
            minHeight = 0
            minimumHeight = 0
            background = expressiveSurfaceDrawable(palette.errorContainer, Color.TRANSPARENT, dp(999))
            setOnClickListener { onClick() }
        }

    private fun expressiveSurfaceDrawable(fillColor: Int, strokeColor: Int, radiusPx: Int): GradientDrawable =
        GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = radiusPx.toFloat()
            setColor(fillColor)
            if (strokeColor != Color.TRANSPARENT) {
                setStroke(dp(1), strokeColor)
            }
        }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    private fun showEngineCapabilitiesDialog() {
        val c = CatalogRepository.getEngineCapabilitiesJson()
        val msg = buildString {
            append("Engine Core:\n${c.optString("engineBackend", "Rust SIMD")}\n\n")
            append("Video & HDR: ${c.optInt("videoFormatCount", 33)} Video · ${c.optInt("hdrDefaultCount", 5)} HDR\n")
            append("Opt-In Patent Flags: VVC=${if (c.optBoolean("vvcEnabled")) "ON" else "OFF"} · SL-HDR/Vivid=${if (c.optBoolean("patentHdrEnabled")) "ON" else "OFF"}\n\n")
            append("Dolby Vision: ${c.optString("dolbyVisionPolicy")}\n")
            append("Discs: ${c.optString("discPolicy")}\n\n")
            append("Audio (${c.optInt("audioSoftwareBedCount", 17)} SW/Bed):\n")
            append("• ${c.optString("ac4Policy")}\n")
            append("• ${c.optString("spatialObjectsPolicy")}\n\n")
            append("Fallback: ${c.optString("ffmpegFallbackPolicy")}\n")
            append("Privacy: 100% Local On-Device Playback · Zero User Data Collection\n")
            append("License: 100% Free & Open Source (MITNC-1.0)")
        }
        AlertDialog.Builder(this)
            .setTitle("Codec Policy & Privacy")
            .setMessage(msg)
            .setPositiveButton("Close", null)
            .show()
    }
}
