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
import android.text.TextWatcher
import android.util.Rational
import android.view.GestureDetector
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import io.ngjames.ferrite.CastDeviceRecord
import io.ngjames.ferrite.CatalogRepository
import io.ngjames.ferrite.ChannelProgrammeRecord
import io.ngjames.ferrite.ChannelRecord
import io.ngjames.ferrite.LanDropServer
import io.ngjames.ferrite.NowPlayingItem
import io.ngjames.ferrite.StreamRoute
import io.ngjames.ferrite.player.HybridAndroidPlayer
import io.ngjames.ferrite.player.PlaybackTelemetry
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.abs

/**
 * Unified adaptive Android TV (10-foot D-pad remote) and Phone/Tablet (touch + PiP) UI:
 * - Android TV mode (`UI_MODE_TYPE_TELEVISION`): Fullscreen `SurfaceView`, D-pad Up/Down & CH+/CH-
 *   instant zapping, 0–9 numeric channel entry OSD, translucent focusable Live Guide drawer, and LAN Drop portal.
 * - Phone / Tablet mode: Touch swipe-to-zap on `SurfaceView`, Picture-in-Picture (`enterPictureInPictureMode`),
 *   off-screen background audio playback, live subtitle caption overlay, DLNA / Google Cast / AirPlay casting,
 *   Hardware/Software `MediaCodec` switch, and IPv4/IPv6 + HTTP/SOCKS5 Smart Routing & Proxy settings.
 */
class MainActivity : AppCompatActivity() {

    private val uiScope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var catalog: CatalogRepository
    private lateinit var player: HybridAndroidPlayer
    private var lanServer: LanDropServer? = null

    private var isTelevision: Boolean = false
    private var isGuideVisible: Boolean = true
    private var isFullscreen: Boolean = false
    private var showHud: Boolean = true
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
    private var searchQuery: String = ""

    private var channels: List<ChannelRecord> = emptyList()
    private var nowPlaying: Map<Long, NowPlayingItem> = emptyMap()

    // Direct programmatic cinema UI views (zero XML layout inflation overhead, 60fps on budget TV sticks)
    private lateinit var rootContainer: FrameLayout
    private lateinit var surfaceView: SurfaceView
    private lateinit var guideOverlay: LinearLayout
    private lateinit var leftRail: LinearLayout
    private lateinit var rightPane: LinearLayout
    private lateinit var hudTextView: TextView
    private lateinit var subtitleTextView: TextView
    private lateinit var numericZapBadge: TextView
    private lateinit var exitFullscreenBadge: Button
    private lateinit var groupListView: ListView
    private lateinit var channelListView: ListView
    private var fullscreenToggleButton: Button? = null
    private var mcpActionButton: Button? = null

    private val numericBuffer = StringBuilder()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val commitNumericZapRunnable = Runnable {
        val num = numericBuffer.toString().toIntOrNull()
        numericBuffer.clear()
        numericZapBadge.visibility = View.GONE
        if (num != null && num in 1..channels.size) {
            playChannel(channels[num - 1], hideGuideOnSelect = isTelevision)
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
            contentResolver.openInputStream(uri)?.use { stream ->
                val raw = String(stream.readBytes(), Charsets.UTF_8)
                catalog.importPlaylistText(name = "Local File", rawText = raw)
                reloadCatalogAndUi()
            }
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
                reloadCatalogAndUi()
            }.onFailure {
                Toast.makeText(this, "Restore failed: ${it.message}", Toast.LENGTH_LONG).show()
            }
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
        showHud = settings.showDiagnosticsHud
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
        if (::hudTextView.isInitialized) {
            renderHud(player.telemetry, null)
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
        player = HybridAndroidPlayer(this).apply {
            catalogRef = catalog
            onStateChanged = { telemetry, errMsg ->
                renderHud(telemetry, errMsg)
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
        lanServer?.stop()
        player.stop()
        catalog.close()
        uiScope.cancel()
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

    // MARK: - 10-Foot Android TV Remote Control Key Dispatch

    override fun onKeyDown(keyCode: Int, event: KeyEvent?): Boolean {
        if (keyCode in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 && (!isGuideVisible || (!channelListView.hasFocus() && !isEditingText()))) {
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
                return true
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
                toggleGuideOverlay()
                return true
            }
            KeyEvent.KEYCODE_DPAD_UP -> {
                if (!isGuideVisible) {
                    zapRelative(-1)
                    return true
                }
            }
            KeyEvent.KEYCODE_DPAD_DOWN -> {
                if (!isGuideVisible) {
                    zapRelative(1)
                    return true
                }
            }
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER -> {
                if (!isGuideVisible) {
                    toggleGuideOverlay()
                    return true
                }
            }
            KeyEvent.KEYCODE_BACK -> {
                if (isFullscreen) {
                    setFullscreenMode(false)
                    return true
                }
                if (isGuideVisible && player.currentChannel != null) {
                    toggleGuideOverlay()
                    return true
                }
            }
        }
        return super.onKeyDown(keyCode, event)
    }

    private fun applyGuideOrientationLayout(config: Configuration) {
        if (!::guideOverlay.isInitialized || !::leftRail.isInitialized || !::rightPane.isInitialized) return
        val horizontal = isTelevision || config.orientation == Configuration.ORIENTATION_LANDSCAPE
        guideOverlay.orientation = if (horizontal) LinearLayout.HORIZONTAL else LinearLayout.VERTICAL
        if (horizontal) {
            leftRail.layoutParams = LinearLayout.LayoutParams(dp(275), MATCH_PARENT).apply { rightMargin = dp(12) }
            rightPane.layoutParams = LinearLayout.LayoutParams(dp(420), MATCH_PARENT)
        } else {
            leftRail.layoutParams = LinearLayout.LayoutParams(MATCH_PARENT, dp(220)).apply { bottomMargin = dp(10) }
            rightPane.layoutParams = LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f)
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        applyGuideOrientationLayout(newConfig)
        if (::rootContainer.isInitialized) {
            rootContainer.post { updateVideoSurfaceAspectRatio(lastVideoWidth, lastVideoHeight) }
        }
    }

    private fun isEditingText(): Boolean = currentFocus is EditText

    private fun toggleGuideOverlay() {
        isGuideVisible = !isGuideVisible
        guideOverlay.visibility = if (isGuideVisible) View.VISIBLE else View.GONE
        if (::exitFullscreenBadge.isInitialized) {
            exitFullscreenBadge.visibility = if (isFullscreen && !isGuideVisible) View.VISIBLE else View.GONE
        }
        if (isGuideVisible) {
            channelListView.requestFocus()
        }
    }

    private fun toggleFullscreenMode() {
        setFullscreenMode(!isFullscreen)
    }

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
        if (enable) {
            isGuideVisible = false
            guideOverlay.visibility = View.GONE
        }
        if (::exitFullscreenBadge.isInitialized) {
            exitFullscreenBadge.visibility = if (enable && !isGuideVisible) View.VISIBLE else View.GONE
        }
        fullscreenToggleButton?.text = if (enable) "Exit Full" else "Full"
        if (::rootContainer.isInitialized) {
            rootContainer.post { updateVideoSurfaceAspectRatio(lastVideoWidth, lastVideoHeight) }
        }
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

    // MARK: - Programmatic Dark Cinema Layout (TV + Phone/Tablet)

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

        // 1. Video SurfaceView (aspect-fitted & centered inside root container)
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
                toggleGuideOverlay()
                return true
            }

            override fun onDoubleTap(e: MotionEvent): Boolean {
                player.togglePlayPause()
                return true
            }

            override fun onFling(e1: MotionEvent?, e2: MotionEvent, velocityX: Float, velocityY: Float): Boolean {
                if (abs(velocityY) > abs(velocityX) && abs(velocityY) > 600f) {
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
        root.setOnTouchListener { _, ev ->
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
            setPadding(dp(16), dp(8), dp(16), dp(8))
            visibility = View.GONE
        }
        root.addView(
            subtitleTextView,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL).apply {
                setMargins(dp(32), dp(16), dp(32), dp(36))
            }
        )
        applySubtitleOverlayStyle()

        // 3. Top-Right Diagnostics HUD
        hudTextView = TextView(this).apply {
            setTextColor(Color.parseColor("#E5E7EB"))
            textSize = 11f
            typeface = Typeface.MONOSPACE
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = roundedCard("#CC0B0F19", "#33FFFFFF", dp(10))
            visibility = View.GONE
        }
        root.addView(
            hudTextView,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.TOP or Gravity.END).apply {
                setMargins(dp(16), dp(16), dp(16), dp(16))
            }
        )

        // 4. Numeric Remote Channel Entry Badge ("CH 12")
        numericZapBadge = TextView(this).apply {
            setTextColor(Color.WHITE)
            textSize = 24f
            typeface = Typeface.DEFAULT_BOLD
            setPadding(dp(18), dp(10), dp(18), dp(10))
            background = roundedCard("#DD1D4ED8", "#66FFFFFF", dp(12))
            visibility = View.GONE
        }
        root.addView(
            numericZapBadge,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.TOP or Gravity.START).apply {
                setMargins(dp(24), dp(68), dp(24), dp(24))
            }
        )

        // 4b. Floating Exit Full Screen pill when in fullscreen mode
        exitFullscreenBadge = makeActionButton("Exit Full") { setFullscreenMode(false) }.apply {
            visibility = View.GONE
            background = roundedCard("#CC111827", "#55FFFFFF", dp(10))
        }
        root.addView(
            exitFullscreenBadge,
            FrameLayout.LayoutParams(WRAP_CONTENT, WRAP_CONTENT, Gravity.TOP or Gravity.START).apply {
                setMargins(dp(16), dp(16), dp(16), dp(16))
            }
        )

        // 5. Translucent Live Guide & Controls Drawer
        guideOverlay = LinearLayout(this).apply {
            orientation = if (isTelevision || resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE) {
                LinearLayout.HORIZONTAL
            } else {
                LinearLayout.VERTICAL
            }
            setPadding(dp(16), dp(16), dp(16), dp(16))
        }

        leftRail = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(14), dp(14), dp(14))
            background = roundedCard("#D90F172A", "#26FFFFFF", dp(14))
        }

        val brandTitle = TextView(this).apply {
            text = if (isTelevision) "Ferrite TV" else "Ferrite"
            textSize = 20f
            typeface = Typeface.DEFAULT_BOLD
            setTextColor(Color.WHITE)
        }
        leftRail.addView(brandTitle)

        val actionRow1 = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(2))
        }
        actionRow1.addView(makeActionButton("+ Source") { showImportDialog() })
        actionRow1.addView(makeActionButton("EPG") { showEpgScheduleDialog() })
        actionRow1.addView(makeActionButton("Cast") { showCastDialog() })
        actionRow1.addView(makeActionButton("HUD") {
            showHud = !showHud
            renderHud(player.telemetry, null)
        })
        val fullBtn = makeActionButton(if (isFullscreen) "Exit Full" else "Full") {
            toggleFullscreenMode()
        }
        fullscreenToggleButton = fullBtn
        actionRow1.addView(fullBtn)
        if (!isTelevision && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            actionRow1.addView(makeActionButton("PiP") { enterPip() })
        }
        leftRail.addView(
            HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                addView(actionRow1)
            },
            LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT)
        )

        val actionRow2 = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(2), 0, dp(8))
        }
        actionRow2.addView(makeActionButton("Lib") { showLibraryDialog() })
        actionRow2.addView(makeActionButton("Guide") { showTvGuideGridDialog() })
        actionRow2.addView(makeActionButton("Shares") { showSharesDialog() })
        actionRow2.addView(makeActionButton("Plug") { showPluginsDialog() })
        val prefBtn = makeActionButton("Prefs") { showSettingsDialog() }
        mcpActionButton = null
        actionRow2.addView(prefBtn)
        leftRail.addView(
            HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                addView(actionRow2)
            },
            LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT)
        )

        groupListView = ListView(this).apply {
            dividerHeight = 0
        }
        leftRail.addView(groupListView, LinearLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))

        rightPane = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(14), dp(14), dp(14), dp(14))
            background = roundedCard("#D90F172A", "#26FFFFFF", dp(14))
        }

        val searchBox = EditText(this).apply {
            hint = "Search channels & groups (FTS5)…"
            setHintTextColor(Color.parseColor("#9CA3AF"))
            setTextColor(Color.WHITE)
            textSize = 14f
            setSingleLine(true)
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                    searchQuery = s?.toString()?.trim() ?: ""
                    reloadChannelsOnly()
                }
                override fun afterTextChanged(s: Editable?) {}
            })
        }
        rightPane.addView(searchBox, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))

        channelListView = ListView(this).apply {
            isFocusable = true
            setOnItemClickListener { _, _, position, _ ->
                channels.getOrNull(position)?.let { ch ->
                    playChannel(ch, hideGuideOnSelect = isTelevision)
                }
            }
            setOnItemLongClickListener { _, _, position, _ ->
                channels.getOrNull(position)?.let { ch ->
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
                true
            }
        }
        rightPane.addView(channelListView, LinearLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))

        guideOverlay.addView(leftRail)
        guideOverlay.addView(rightPane)
        applyGuideOrientationLayout(resources.configuration)

        root.addView(guideOverlay, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        return root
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
                    cornerRadius = dp(4).toFloat()
                    setColor(Color.argb(alpha.coerceAtLeast(180), 0, 0, 0))
                }
            }
            else -> {
                subtitleTextView.setShadowLayer(4f, 0f, 2f, Color.BLACK)
                subtitleTextView.background = GradientDrawable().apply {
                    shape = GradientDrawable.RECTANGLE
                    cornerRadius = dp(8).toFloat()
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
            val bottomMargin = if (subtitlePosition.equals("bottom", ignoreCase = true)) dp(36) else dp(16)
            lp.setMargins(dp(32), topMargin, dp(32), bottomMargin)
            subtitleTextView.layoutParams = lp
        }
    }

    private fun reloadCatalogAndUi() {
        val groups = catalog.listGroups()
        val groupLabels = mutableListOf("All Channels", "★ Favorites")
        groupLabels.addAll(groups.map { "${it.name} (${it.channelCount})" })

        groupListView.adapter = ArrayAdapter(this, android.R.layout.simple_list_item_1, groupLabels)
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
    }

    private fun reloadChannelsOnly() {
        channels = if (searchQuery.isNotEmpty()) {
            catalog.searchChannels(searchQuery)
        } else {
            catalog.listChannels(groupName = activeGroupFilter, favoritesOnly = favoritesOnly)
        }

        val rows = channels.mapIndexed { idx, ch ->
            val fav = if (ch.isFavorite) " ★" else ""
            val cu = if (ch.hasCatchup) " ↺" else ""
            val epg = nowPlaying[ch.id]?.let { " · ${it.title}" } ?: " · ${ch.groupName}"
            "${idx + 1}. ${ch.name}$fav$cu$epg"
        }
        channelListView.adapter = ArrayAdapter(this, android.R.layout.simple_list_item_1, rows)
    }

    private fun playChannel(channel: ChannelRecord, hideGuideOnSelect: Boolean) {
        val streamRoutes = catalog.getStreams(channel.id)
        player.playChannel(channel, streamRoutes)
        if (hideGuideOnSelect) {
            isGuideVisible = false
            guideOverlay.visibility = View.GONE
        }
    }

    private fun zapRelative(delta: Int) {
        if (channels.isEmpty()) return
        val curId = player.currentChannel?.id
        val curIdx = channels.indexOfFirst { it.id == curId }
        val nextIdx = if (curIdx < 0) 0 else (curIdx + delta + channels.size) % channels.size
        playChannel(channels[nextIdx], hideGuideOnSelect = false)
    }

    private fun renderHud(t: PlaybackTelemetry, errMsg: String?) {
        if (errMsg != null) {
            Toast.makeText(this, errMsg, Toast.LENGTH_SHORT).show()
        }

        if (t.width > 0 && t.height > 0 && (t.width != lastVideoWidth || t.height != lastVideoHeight)) {
            lastVideoWidth = t.width
            lastVideoHeight = t.height
            updateVideoSurfaceAspectRatio(t.width, t.height)
        }

        // Update live subtitle caption overlay independently of HUD visibility
        if (player.subtitlesEnabled && t.activeSubtitle.isNotBlank() && t.engineName != "IDLE") {
            subtitleTextView.text = t.activeSubtitle
            subtitleTextView.visibility = View.VISIBLE
        } else {
            subtitleTextView.visibility = View.GONE
        }

        if (!showHud || t.engineName == "IDLE") {
            hudTextView.visibility = View.GONE
            return
        }
        hudTextView.visibility = View.VISIBLE
        val res = if (t.width > 0 && t.height > 0) {
            val scan = if (t.isInterlaced) "i" else "p"
            val fpsStr = if (t.fps > 0.5) String.format(Locale.US, "@%.1ffps", t.fps) else ""
            val depthStr = if (t.bitDepth > 0) " · ${t.bitDepth}-bit" else ""
            val hdr = if (t.hdrBadge.isNotEmpty()) " · ${t.hdrBadge}" else ""
            "${t.width}x${t.height}$scan$fpsStr$depthStr$hdr"
        } else "—"
        val zap = t.startupMs?.let { " · Zap ${it}ms" } ?: ""
        val fb = t.fallbackReason?.let { " ($it)" } ?: ""
        val decBadge = if (t.decodeBadge.isNotEmpty()) " [${t.decodeBadge}]" else ""
        val decName = t.decoderName.ifBlank { t.decodeBadge.ifBlank { "Auto" } }
        val outMode = when (player.audioOutputMode) {
            "passthrough" -> "HDMI IEC 61937 PASSTHROUGH"
            "surround" -> "5.1/7.1 BED"
            else -> player.audioOutputMode.uppercase(Locale.US)
        }
        val streamStats = if (t.tsPackets > 0) {
            String.format(
                Locale.US,
                "%.2f Mbps · %.2fx · Buf %.0f ms · %d TS · %d CC · Drop %d",
                t.bitrateMbps,
                t.playbackRate,
                t.bufferedMs,
                t.tsPackets,
                t.ccDiscontinuities,
                t.droppedFrames
            )
        } else {
            String.format(
                Locale.US,
                "%.2f Mbps · %.2fx · Buf %.0f ms · Drop %d",
                t.bitrateMbps,
                t.playbackRate,
                t.bufferedMs,
                t.droppedFrames
            )
        }
        val sysSummary = buildString {
            append(String.format(Locale.US, "CPU %.1f%% · RAM %.0f MB", t.cpuPercent, t.memoryMb))
            val vram = t.vramMb
            if (vram != null && vram > 0.5) {
                append(String.format(Locale.US, " · VRAM %.0f MB", vram))
            } else {
                append(" · VRAM N/A")
            }
        }
        hudTextView.text = buildString {
            append("${t.engineName}$decBadge$zap$fb\n")
            append("VIDEO : ${t.videoCodec} · $res\n")
            append("AUDIO : ${t.audioSummary} · OUT $outMode\n")
            append("DECODE: $decName\n")
            append("STREAM: $streamStats\n")
            append("SYS   : $sysSummary")
            if (t.networkBadge.isNotEmpty()) {
                append("\nNET   : ${t.networkBadge} · Route #${player.activeRouteIdx + 1}")
            }
        }
    }

    // MARK: - IPTV Importer (M3U URL, Xtream Codes, Local File SAF, & LAN Web Drop)

    private fun showImportDialog() {
        val options = arrayOf(
            "M3U / M3U8 URL + XMLTV EPG",
            "Xtream Codes Account",
            "Local .m3u / .txt File",
            "LAN Web Drop (Send from Phone/PC)"
        )
        AlertDialog.Builder(this)
            .setTitle("Add IPTV Source")
            .setItems(options) { _, which ->
                when (which) {
                    0 -> showM3uUrlDialog()
                    1 -> showXtreamDialog()
                    2 -> pickLocalM3uLauncher.launch(arrayOf("*/*"))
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
            .setTitle("Import M3U Playlist")
            .setView(box)
            .setPositiveButton("Import") { _, _ ->
                val url = urlIn.text.toString().trim()
                val name = nameIn.text.toString().trim().ifEmpty { "M3U Playlist" }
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
                            name = form["name"]?.ifBlank { "LAN M3U" } ?: "LAN M3U",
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
            Toast.makeText(this, "Select a channel first to view its EPG & Catch-up archive", Toast.LENGTH_SHORT).show()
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
                    player.playChannel(ch, catalog.getStreams(ch.id), overrideUrl = p.catchupUrl)
                    if (isTelevision) toggleGuideOverlay()
                } else if (p.isLive) {
                    playChannel(ch, hideGuideOnSelect = isTelevision)
                }
            }
            .setNegativeButton("Close", null)
            .show()
    }

    // MARK: - Decode Switch, HDR, Audio Track, Subtitles & Off-Screen Playback Dialogs

    private fun showAudioHdrSubtitleDialog() {
        val t = player.telemetry
        val activeHdr = t.hdrBadge.ifEmpty { "SDR" }
        val subStatus = if (player.subtitlesEnabled) "ON" else "OFF"
        val offscreenStatus = if (player.backgroundPlayOffscreen) "Enabled (Audio Continues)" else "Disabled (Pause Off-Screen)"

        val options = arrayOf(
            "Video Decode: ${player.decodeMode.uppercase(Locale.US)} (Active: ${t.decodeBadge})",
            "HDR Preference: ${player.hdrPreference} (Active: $activeHdr)",
            "Audio Track (${t.audioSummary})",
            "Subtitles: $subStatus · Delay ${player.subtitleDelayMs} ms · ${(subtitleScale * 100).toInt()}%",
            "Off-Screen Play: $offscreenStatus"
        )
        AlertDialog.Builder(this)
            .setTitle("Video, Audio, HDR & Subtitles")
            .setItems(options) { _, which ->
                when (which) {
                    0 -> showDecodeModePicker()
                    1 -> showHdrModePicker()
                    2 -> showAudioTrackPicker()
                    3 -> showSubtitleOptionsDialog()
                    4 -> {
                        val next = !player.backgroundPlayOffscreen
                        player.backgroundPlayOffscreen = next
                        persistSettingsPatch("backgroundPlayOffscreen" to next)
                        Toast.makeText(
                            this,
                            if (next) "Off-screen background audio enabled" else "Playback will pause when off-screen",
                            Toast.LENGTH_SHORT
                        ).show()
                    }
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
                Toast.makeText(this, "HDR Mode: ${modes[idx].second}", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun showAudioTrackPicker() {
        val root = runCatching { JSONObject(player.getAudioTracksJson()) }.getOrNull()
        val tracksArr = root?.optJSONArray("tracks")
        if (tracksArr == null || tracksArr.length() == 0) {
            Toast.makeText(this, "No alternate MPEG-TS audio tracks available on this stream", Toast.LENGTH_SHORT).show()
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
            .setTitle("Select Broadcast Audio Track")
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
                })
            }
        } else {
            val autoPrefix = if (player.subtitlesEnabled) "✓ " else ""
            entries.add("${autoPrefix}Enable Auto Captions (CEA-608 / Teletext / HLS WebVTT)" to {
                player.selectSubtitleTrack(0)
                persistSettingsPatch("subtitlesEnabled" to true)
            })
        }

        entries.add("Subtitle Timing: -250 ms (Current: ${player.subtitleDelayMs} ms)" to {
            val next = player.subtitleDelayMs - 250
            player.updateSubtitleDelay(next)
            persistSettingsPatch("subtitleDelayMs" to next)
            Toast.makeText(this, "Subtitle delay: $next ms", Toast.LENGTH_SHORT).show()
        })
        entries.add("Subtitle Timing: +250 ms (Current: ${player.subtitleDelayMs} ms)" to {
            val next = player.subtitleDelayMs + 250
            player.updateSubtitleDelay(next)
            persistSettingsPatch("subtitleDelayMs" to next)
            Toast.makeText(this, "Subtitle delay: $next ms", Toast.LENGTH_SHORT).show()
        })
        if (player.subtitleDelayMs != 0) {
            entries.add("Reset Subtitle Timing (0 ms)" to {
                player.updateSubtitleDelay(0)
                persistSettingsPatch("subtitleDelayMs" to 0)
            })
        }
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
            Toast.makeText(this, "Subtitle color: ${next.second}", Toast.LENGTH_SHORT).show()
        })

        val styles = listOf("boxed" to "Boxed", "outline" to "Outline", "shadow" to "Drop Shadow", "cinema" to "Cinema Bar")
        val curStyleName = styles.firstOrNull { it.first.equals(subtitleStyle, ignoreCase = true) }?.second ?: subtitleStyle
        entries.add("Subtitle Style: $curStyleName (tap to cycle)" to {
            val idx = styles.indexOfFirst { it.first.equals(subtitleStyle, ignoreCase = true) }
            val next = styles[(idx + 1) % styles.size]
            subtitleStyle = next.first
            applySubtitleOverlayStyle()
            persistSettingsPatch("subtitleStyle" to next.first)
            Toast.makeText(this, "Subtitle style: ${next.second}", Toast.LENGTH_SHORT).show()
        })

        val fonts = listOf("system" to "System", "sans" to "Sans-Serif", "serif" to "Serif", "mono" to "Monospace")
        val curFontName = fonts.firstOrNull { it.first.equals(subtitleFontFamily, ignoreCase = true) }?.second ?: subtitleFontFamily
        entries.add("Subtitle Font: $curFontName (tap to cycle)" to {
            val idx = fonts.indexOfFirst { it.first.equals(subtitleFontFamily, ignoreCase = true) }
            val next = fonts[(idx + 1) % fonts.size]
            subtitleFontFamily = next.first
            applySubtitleOverlayStyle()
            persistSettingsPatch("subtitleFontFamily" to next.first)
            Toast.makeText(this, "Subtitle font: ${next.second}", Toast.LENGTH_SHORT).show()
        })

        entries.add("Subtitle Bold Text: ${if (subtitleBold) "ON" else "OFF"}" to {
            subtitleBold = !subtitleBold
            applySubtitleOverlayStyle()
            persistSettingsPatch("subtitleBold" to subtitleBold)
            Toast.makeText(this, "Subtitle bold: ${if (subtitleBold) "ON" else "OFF"}", Toast.LENGTH_SHORT).show()
        })

        val opacities = listOf(0.25f to "25%", 0.50f to "50%", 0.68f to "68%", 0.90f to "90%")
        val curOpacityLabel = "${(subtitleBgOpacity * 100f).toInt()}%"
        entries.add("Background Opacity: $curOpacityLabel (tap to cycle)" to {
            val idx = opacities.indexOfFirst { abs(it.first - subtitleBgOpacity) < 0.08f }
            val next = opacities[(idx + 1) % opacities.size]
            subtitleBgOpacity = next.first
            applySubtitleOverlayStyle()
            persistSettingsPatch("subtitleBgOpacity" to next.first.toDouble())
            Toast.makeText(this, "Subtitle background opacity: ${next.second}", Toast.LENGTH_SHORT).show()
        })

        val positions = listOf("bottom" to "Bottom", "middle" to "Middle", "top" to "Top")
        val curPosName = positions.firstOrNull { it.first.equals(subtitlePosition, ignoreCase = true) }?.second ?: subtitlePosition
        entries.add("Subtitle Position: $curPosName (tap to cycle)" to {
            val idx = positions.indexOfFirst { it.first.equals(subtitlePosition, ignoreCase = true) }
            val next = positions[(idx + 1) % positions.size]
            subtitlePosition = next.first
            applySubtitleOverlayStyle()
            persistSettingsPatch("subtitlePosition" to next.first)
            Toast.makeText(this, "Subtitle position: ${next.second}", Toast.LENGTH_SHORT).show()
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
                items.add("⏯ Pause / Resume on $targetName" to {
                    val act = if (session.isPlaying) "pause" else "play"
                    uiScope.launch(Dispatchers.IO) {
                        runCatching { catalog.controlCasting(act) }
                    }
                })
                items.add("⏹ Stop Casting ($targetName)" to {
                    uiScope.launch {
                        withContext(Dispatchers.IO) { runCatching { catalog.controlCasting("stop") } }
                        Toast.makeText(this@MainActivity, "Stopped remote cast session", Toast.LENGTH_SHORT).show()
                    }
                })
            }

            for (dev in devices) {
                items.add("Cast to ${dev.name} [${dev.protocolName} · ${dev.host}:${dev.port}]" to {
                    castCurrentChannelTo(dev)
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

    private fun castCurrentChannelTo(dev: CastDeviceRecord) {
        val ch = player.currentChannel
        val url = player.routes.getOrNull(player.activeRouteIdx)?.url ?: ch?.activeUrl
        if (ch == null || url.isNullOrBlank()) {
            Toast.makeText(this, "Start playing a channel first to cast it", Toast.LENGTH_SHORT).show()
            return
        }
        uiScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { catalog.startCasting(dev.id, url, ch.name, ch.logoUrl) }
            }
            res.onSuccess {
                Toast.makeText(this@MainActivity, "Casting ${ch.name} to ${dev.name} (${dev.protocolName})", Toast.LENGTH_LONG).show()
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
                            if (player.currentChannel != null) {
                                castCurrentChannelTo(dev)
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

                val patch = JSONObject().apply {
                    put("ipStackMode", selectedIpMode)
                    put("smartRoutingEnabled", smartOn)
                    put("proxyMode", selectedProxyMode)
                    put("proxyUrl", pUrl)
                }
                runCatching { catalog.updateSettings(patch.toString()) }

                player.currentChannel?.let { ch ->
                    player.playChannel(ch, catalog.getStreams(ch.id))
                }
                Toast.makeText(
                    this,
                    "Applied ${selectedIpMode.uppercase(Locale.US)} · Proxy ${selectedProxyMode.uppercase(Locale.US)}",
                    Toast.LENGTH_SHORT
                ).show()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    // MARK: - Embedded Model Context Protocol (MCP) Server Menu & Command Loop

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
                val clipVal = if ((authEnabled || mcpAllowLan) && currentToken.isNotEmpty()) {
                    "URL: ${catalog.mcpEndpointUrl}\nAuthorization: Bearer $currentToken"
                } else {
                    catalog.mcpEndpointUrl
                }
                val cb = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cb?.setPrimaryClip(ClipData.newPlainText("Ferrite MCP", clipVal))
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
                mcpActionButton?.text = "MCP ●"
                if (persist) {
                    persistSettingsPatch("mcpEnabled" to true, "mcpAllowLan" to mcpAllowLan)
                }
                pushMcpStatus()
                mainHandler.postDelayed(mcpPollRunnable, 250L)
            } else {
                mcpActionButton?.text = "MCP"
                Toast.makeText(this, "Failed to bind MCP server on port $mcpConfiguredPort", Toast.LENGTH_LONG).show()
            }
        } else {
            catalog.stopMcpServer()
            mcpActionButton?.text = "MCP"
            if (persist) {
                persistSettingsPatch("mcpEnabled" to false)
            }
        }
    }

    private fun pushMcpStatus() {
        if (!catalog.isMcpRunning) return
        val ch = player.currentChannel
        val t = player.telemetry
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
            put("showDiagnosticsHud", showHud)
            put("showEpg", isGuideVisible)
            put("currentChannelId", ch?.id ?: JSONObject.NULL)
            put("currentChannelName", ch?.name ?: JSONObject.NULL)
            put("currentGroupName", ch?.groupName ?: JSONObject.NULL)
            put("currentStreamUrl", ch?.activeUrl ?: JSONObject.NULL)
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
                            player.playChannel(found, catalog.getStreams(found.id), routeIndex = routeIdx)
                        }
                    }
                }
                "playback_control" -> {
                    when (obj.optString("action")) {
                        "play" -> if (!player.isPlaying) player.togglePlayPause()
                        "pause" -> if (player.isPlaying) player.togglePlayPause()
                        "toggle_play_pause" -> player.togglePlayPause()
                        "stop" -> player.stop()
                        "next_channel" -> zapRelative(1)
                        "previous_channel" -> zapRelative(-1)
                        "return_to_live" -> player.currentChannel?.let { playChannel(it, hideGuideOnSelect = false) }
                        "toggle_pip" -> enterPip()
                    }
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
                        showHud = obj.optBoolean("showDiagnosticsHud")
                        renderHud(player.telemetry, null)
                    }
                    if (obj.has("showEpg") && !obj.isNull("showEpg")) {
                        val wantGuide = obj.optBoolean("showEpg")
                        if (wantGuide != isGuideVisible) toggleGuideOverlay()
                    }
                }
                "play_catchup" -> {
                    val cid = obj.optLong("channelId", 0L)
                    val cuUrl = obj.optString("catchupUrl", "")
                    if (cid > 0L && cuUrl.isNotEmpty()) {
                        val found = channels.firstOrNull { it.id == cid }
                            ?: catalog.listChannels().firstOrNull { it.id == cid }
                        if (found != null) {
                            player.playChannel(found, catalog.getStreams(found.id), overrideUrl = cuUrl)
                        }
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
                "reload_catalog" -> reloadCatalogAndUi()
                "apply_settings" -> {
                    val st = obj.optJSONObject("settings")
                    if (st != null) {
                        var subStyleDirty = false
                        player.volumeLevel = st.optDouble("defaultVolume", player.volumeLevel.toDouble()).toFloat()
                        if (st.has("enginePreference") && !st.isNull("enginePreference")) {
                            player.engineMode = engineModeFromPreference(st.optString("enginePreference", "auto"))
                        }
                        if (st.has("hdrPreference") && !st.isNull("hdrPreference")) {
                            player.hdrPreference = st.optString("hdrPreference", player.hdrPreference)
                        }
                        if (st.has("decodeMode") && !st.isNull("decodeMode")) {
                            player.decodeMode = st.optString("decodeMode", player.decodeMode)
                        }
                        if (st.has("audioOutputMode") && !st.isNull("audioOutputMode")) {
                            player.audioOutputMode = st.optString("audioOutputMode", player.audioOutputMode)
                        }
                        player.backgroundPlayOffscreen = st.optBoolean("backgroundPlayOffscreen", player.backgroundPlayOffscreen)
                        if (st.has("subtitlesEnabled")) {
                            player.setSubtitlesActive(st.optBoolean("subtitlesEnabled", player.subtitlesEnabled))
                        }
                        if (st.has("subtitleDelayMs")) {
                            player.updateSubtitleDelay(st.optInt("subtitleDelayMs", player.subtitleDelayMs))
                        }
                        if (st.has("subtitleScale")) {
                            subtitleScale = st.optDouble("subtitleScale", subtitleScale.toDouble()).toFloat()
                            subStyleDirty = true
                        }
                        if (st.has("subtitleBgOpacity")) {
                            subtitleBgOpacity = st.optDouble("subtitleBgOpacity", subtitleBgOpacity.toDouble()).toFloat()
                            subStyleDirty = true
                        }
                        if (st.has("subtitleColor") && !st.isNull("subtitleColor")) {
                            subtitleColor = st.optString("subtitleColor", subtitleColor).ifBlank { "#FFFFFF" }
                            subStyleDirty = true
                        }
                        if (st.has("subtitleStyle") && !st.isNull("subtitleStyle")) {
                            subtitleStyle = st.optString("subtitleStyle", subtitleStyle).ifBlank { "boxed" }
                            subStyleDirty = true
                        }
                        if (st.has("subtitleFontFamily") && !st.isNull("subtitleFontFamily")) {
                            subtitleFontFamily = st.optString("subtitleFontFamily", subtitleFontFamily).ifBlank { "system" }
                            subStyleDirty = true
                        }
                        if (st.has("subtitleBold")) {
                            subtitleBold = st.optBoolean("subtitleBold", subtitleBold)
                            subStyleDirty = true
                        }
                        if (st.has("subtitlePosition") && !st.isNull("subtitlePosition")) {
                            subtitlePosition = st.optString("subtitlePosition", subtitlePosition).ifBlank { "bottom" }
                            subStyleDirty = true
                        }
                        if (subStyleDirty) {
                            applySubtitleOverlayStyle()
                        }
                        player.ipStackMode = st.optString("ipStackMode", player.ipStackMode)
                        player.smartRoutingEnabled = st.optBoolean("smartRoutingEnabled", player.smartRoutingEnabled)
                        player.proxyMode = st.optString("proxyMode", player.proxyMode)
                        player.proxyUrl = st.optString("proxyUrl", player.proxyUrl)
                        showHud = st.optBoolean("showDiagnosticsHud", showHud)
                        renderHud(player.telemetry, null)
                    }
                }
            }
        }
    }

    private fun makeActionButton(title: String, onClick: () -> Unit): Button =
        Button(this).apply {
            text = title
            textSize = 11f
            isAllCaps = false
            setOnClickListener { onClick() }
        }

    private fun roundedCard(fillHex: String, strokeHex: String, radiusPx: Int): GradientDrawable =
        GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = radiusPx.toFloat()
            setColor(Color.parseColor(fillHex))
            setStroke(dp(1), Color.parseColor(strokeHex))
        }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    // =========================================================================
    // Ferrite v0.3 Universal Media Player, 2D TV Guide, Shares, Plugins & Settings
    // =========================================================================

    private fun showLibraryDialog() {
        val items = runCatching { catalog.listMediaItems(limit = 100) }.getOrNull() ?: org.json.JSONArray()
        val labels = Array(items.length()) { i ->
            val o = items.getJSONObject(i)
            val tag = listOfNotNull(
                o.optString("resolutionTag").takeIf { it.isNotBlank() },
                o.optString("hdrTag").takeIf { it.isNotBlank() },
                o.optString("audioTag").takeIf { it.isNotBlank() }
            ).joinToString(" · ")
            val suffix = if (tag.isNotEmpty()) " [$tag]" else ""
            "${o.optString("cleanTitle")}$suffix"
        }
        val msg = if (labels.isEmpty()) "No media items yet. Add Local/SMB/WebDAV/Plex/Jellyfin/Emby/Cloud shares under Shares." else null
        AlertDialog.Builder(this)
            .setTitle("Media Library (${labels.size})")
            .apply {
                if (msg != null) setMessage(msg)
                else setItems(labels) { _, which ->
                    val o = items.getJSONObject(which)
                    val url = o.optString("streamUrl")
                    val title = o.optString("cleanTitle")
                    val ch = ChannelRecord(
                        id = -1L, playlistId = 0L, name = title, groupName = "Library",
                        logoUrl = o.optString("posterUrl").ifBlank { null },
                        hasCatchup = false, catchupDays = 0, isFavorite = false,
                        preferredStreamIdx = 0, activeUrl = url,
                        activeUserAgent = null, activeReferer = null, streamCount = 1
                    )
                    player.playChannel(ch, listOf(StreamRoute(0, url, "Direct", null, null)))
                    if (isTelevision) {
                        isGuideVisible = false
                        guideOverlay.visibility = View.GONE
                    }
                }
            }
            .setNeutralButton("Add URL/Path") { _, _ ->
                val input = EditText(this).apply { hint = "/sdcard/Movies/film.mkv or https://..." }
                AlertDialog.Builder(this)
                    .setTitle("Add Media Item")
                    .setView(input)
                    .setPositiveButton("Add") { _, _ ->
                        val p = input.text.toString().trim()
                        if (p.isNotEmpty()) {
                            runCatching { catalog.importLocalMediaPath(p) }
                            Toast.makeText(this, "Added to Library", Toast.LENGTH_SHORT).show()
                        }
                    }
                    .setNegativeButton("Cancel", null)
                    .show()
            }
            .setNegativeButton("Close", null)
            .show()
    }

    private fun showTvGuideGridDialog() {
        val now = System.currentTimeMillis() / 1000L
        val rows = runCatching {
            catalog.listTvGuideGrid(0L, now - 1800L, now + 6 * 3600L, now, 40)
        }.getOrNull() ?: org.json.JSONArray()
        val lines = Array(rows.length()) { i ->
            val r = rows.getJSONObject(i)
            val ch = r.getJSONObject("channel")
            val progs = r.getJSONArray("programmes")
            val summary = if (progs.length() == 0) {
                "Live stream"
            } else {
                buildString {
                    for (j in 0 until minOf(3, progs.length())) {
                        if (j > 0) append("  |  ")
                        val p = progs.getJSONObject(j)
                        if (p.optBoolean("isLive")) append("● ")
                        append(p.optString("title"))
                    }
                }
            }
            "${ch.optString("name")} — $summary"
        }
        AlertDialog.Builder(this)
            .setTitle("TV Guide Grid (${lines.size} ch)")
            .apply {
                if (lines.isEmpty()) setMessage("Import a playlist and sync XMLTV EPG to view the TV Guide.")
                else setItems(lines) { _, which ->
                    val chId = rows.getJSONObject(which).getJSONObject("channel").optLong("id")
                    val target = channels.firstOrNull { it.id == chId }
                        ?: catalog.listChannels().firstOrNull { it.id == chId }
                    target?.let { playChannel(it, hideGuideOnSelect = isTelevision) }
                }
            }
            .setNegativeButton("Close", null)
            .show()
    }

    private fun showSharesDialog() {
        val shares = runCatching { catalog.listMediaShares() }.getOrNull() ?: org.json.JSONArray()
        val labels = Array(shares.length()) { i ->
            val s = shares.getJSONObject(i)
            "${s.optString("name")} [${s.optString("protocol").uppercase()}] (${s.optInt("itemCount")} items)"
        }
        AlertDialog.Builder(this)
            .setTitle("Files, Servers & Cloud Shares")
            .apply {
                if (labels.isEmpty()) setMessage("Tap 'Add Share' to connect SMB, NFS, WebDAV/OpenList, Plex, Jellyfin, Emby, DLNA, FTP, Google Drive, Dropbox, OneDrive, Box, pCloud, Yandex, Aliyun, MEGA, or local folders.")
                else setItems(labels) { _, which ->
                    val sid = shares.getJSONObject(which).optLong("id")
                    Toast.makeText(this@MainActivity, "Scanning share...", Toast.LENGTH_SHORT).show()
                    uiScope.launch(Dispatchers.IO) {
                        val msg = runCatching { catalog.scanMediaShare(sid).optString("message", "Scanned!") }
                            .getOrElse { "Scan error: ${it.message}" }
                        withContext(Dispatchers.Main) {
                            Toast.makeText(this@MainActivity, msg, Toast.LENGTH_LONG).show()
                        }
                    }
                }
            }
            .setPositiveButton("Add Share") { _, _ ->
                val form = LinearLayout(this).apply {
                    orientation = LinearLayout.VERTICAL
                    setPadding(dp(18), dp(12), dp(18), dp(4))
                }
                val protoEt = EditText(this).apply { hint = "Protocol: webdav, plex, jellyfin, emby, gdrive, dropbox, onedrive, smb, local, ftp, dlna"; setText("webdav") }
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
                            .put("name", nameEt.text.toString().ifBlank { protoEt.text.toString().uppercase() })
                            .put("protocol", protoEt.text.toString().trim().lowercase())
                            .put("endpointUrl", urlEt.text.toString().trim())
                            .put("username", userEt.text.toString().trim())
                            .put("secretToken", tokenEt.text.toString().trim())
                            .toString()
                        runCatching { catalog.upsertMediaShare(payload) }
                        Toast.makeText(this, "Share saved!", Toast.LENGTH_SHORT).show()
                    }
                    .setNegativeButton("Cancel", null)
                    .show()
            }
            .setNegativeButton("Close", null)
            .show()
    }

    private fun showPluginsDialog() {
        val list = runCatching { catalog.listPlugins() }.getOrNull() ?: org.json.JSONArray()
        val labels = Array(list.length()) { i ->
            val p = list.getJSONObject(i)
            val state = if (p.optBoolean("enabled")) "ON" else "OFF"
            "[$state] ${p.optString("name")} v${p.optString("version")}"
        }
        AlertDialog.Builder(this)
            .setTitle("Plugins (IINA-Style Manifests)")
            .setItems(labels) { _, which ->
                val p = list.getJSONObject(which)
                val id = p.optString("identifier")
                val next = !p.optBoolean("enabled")
                catalog.setPluginEnabled(id, next)
                Toast.makeText(this, "${p.optString("name")}: ${if (next) "Enabled" else "Disabled"}", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Close", null)
            .show()
    }

    private fun showSettingsDialog() {
        val st = runCatching { catalog.getRawSettingsJson() }.getOrNull() ?: JSONObject()
        val audioOutLabel = when (st.optString("audioOutputMode", "auto")) {
            "passthrough" -> "HDMI IEC 61937 Passthrough"
            "surround" -> "Surround 5.1/7.1 Bed"
            "spatial" -> "Spatial Audio (OS Output)"
            else -> st.optString("audioOutputMode", "auto")
        }
        val mcpSummary = buildString {
            append(if (catalog.isMcpRunning) "ON (:$mcpConfiguredPort)" else "OFF")
            if (st.optBoolean("mcpAuthEnabled", false) || mcpAllowLan) append(" · Auth ON")
        }
        val opts = arrayOf(
            "Audio, Video, Decode, HDR & Subtitles…",
            "Network, IPv4/IPv6, Smart Routing & Proxy…",
            "MCP Server & Opt-In Bearer Auth ($mcpSummary)…",
            "Send to TV: Discover LAN Ferrite TVs",
            "Backup: Export Local File (.ferritebackup.json)",
            "Backup: Restore from Local File",
            "Theme: ${st.optString("themeMode", "dark_cinema")} (tap to cycle)",
            "Player Engine: ${st.optString("enginePreference", "auto")} (tap to cycle)",
            "Background Play: ${if (player.backgroundPlayOffscreen) "ON" else "OFF"}",
            "Picture-in-Picture: Enter PiP Now",
            "Audio Output: $audioOutLabel (tap to cycle)",
            "AI / Sharp Upscaling: ${st.optString("upscalingMode", "off")} (tap to cycle)",
            "Preview On/Off: ${if (st.optBoolean("previewEnabled", true)) "ON" else "OFF"}",
            "Skip Intros (IntroDB): ${st.optString("skipIntroMode", "button")} (tap to cycle)",
            "Parental Controls: Set 4-Digit PIN",
            "Cloud Sync (WebDAV): Push Now",
            "Cloud Sync (WebDAV): Pull Now",
            "Codec Policy & Engine Capabilities"
        )
        AlertDialog.Builder(this)
            .setTitle("Ferrite Preferences (v0.3 · Free & Open Source)")
            .setItems(opts) { _, which ->
                when (which) {
                    0 -> showAudioHdrSubtitleDialog()
                    1 -> showNetworkProxyDialog()
                    2 -> showMcpServerDialog()
                    3 -> uiScope.launch(Dispatchers.IO) {
                        val peers = catalog.discoverSendToTvPeers()
                        withContext(Dispatchers.Main) {
                            Toast.makeText(this@MainActivity, "Found ${peers.length()} Ferrite TV receiver(s)", Toast.LENGTH_SHORT).show()
                        }
                    }
                    4 -> exportBackupLauncher.launch("ferrite-backup.ferritebackup.json")
                    5 -> restoreBackupLauncher.launch(arrayOf("application/json", "*/*"))
                    6 -> {
                        val modes = listOf("dark_cinema", "amoled_black", "light", "system")
                        val cur = st.optString("themeMode", "dark_cinema")
                        val next = modes[(modes.indexOf(cur) + 1) % modes.size]
                        persistSettingsPatch("themeMode" to next)
                        Toast.makeText(this, "Theme: $next", Toast.LENGTH_SHORT).show()
                    }
                    7 -> {
                        val engines = listOf("auto", "rust", "native_fallback", "mpv")
                        val cur = st.optString("enginePreference", "auto")
                        val next = engines[(engines.indexOf(cur) + 1) % engines.size]
                        player.engineMode = engineModeFromPreference(next)
                        persistSettingsPatch("enginePreference" to next)
                        player.currentChannel?.let { ch ->
                            player.playChannel(ch, catalog.getStreams(ch.id), routeIndex = player.activeRouteIdx)
                        }
                        Toast.makeText(this, "Engine: $next", Toast.LENGTH_SHORT).show()
                    }
                    8 -> {
                        val nv = !player.backgroundPlayOffscreen
                        player.backgroundPlayOffscreen = nv
                        persistSettingsPatch("backgroundPlayOffscreen" to nv)
                        Toast.makeText(this, "Background Play: ${if (nv) "ON" else "OFF"}", Toast.LENGTH_SHORT).show()
                    }
                    9 -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !isTelevision) enterPip()
                    10 -> {
                        val modes = listOf("auto", "stereo", "surround", "passthrough", "spatial")
                        val cur = st.optString("audioOutputMode", "auto")
                        val next = modes[(modes.indexOf(cur) + 1) % modes.size]
                        player.audioOutputMode = next
                        persistSettingsPatch("audioOutputMode" to next)
                        Toast.makeText(this, "Audio Output: $next", Toast.LENGTH_SHORT).show()
                    }
                    11 -> {
                        val modes = listOf("off", "lanczos", "ai_cas")
                        val cur = st.optString("upscalingMode", "off")
                        val next = modes[(modes.indexOf(cur) + 1) % modes.size]
                        persistSettingsPatch("upscalingMode" to next)
                        Toast.makeText(this, "Upscaling: $next", Toast.LENGTH_SHORT).show()
                    }
                    12 -> {
                        val nv = !st.optBoolean("previewEnabled", true)
                        persistSettingsPatch("previewEnabled" to nv, "liveSnapshotsEnabled" to nv)
                        Toast.makeText(this, "Preview: ${if (nv) "ON" else "OFF"}", Toast.LENGTH_SHORT).show()
                    }
                    13 -> {
                        val modes = listOf("off", "button", "auto")
                        val cur = st.optString("skipIntroMode", "button")
                        val next = modes[(modes.indexOf(cur) + 1) % modes.size]
                        persistSettingsPatch("skipIntroMode" to next)
                        Toast.makeText(this, "Skip Intros: $next", Toast.LENGTH_SHORT).show()
                    }
                    14 -> {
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
                                Toast.makeText(this, "Parental PIN updated", Toast.LENGTH_SHORT).show()
                            }
                            .setNegativeButton("Cancel", null)
                            .show()
                    }
                    15 -> uiScope.launch(Dispatchers.IO) {
                        val msg = runCatching { catalog.pushCloudSync() }.getOrElse { it.message ?: "Sync failed" }
                        withContext(Dispatchers.Main) { Toast.makeText(this@MainActivity, msg, Toast.LENGTH_LONG).show() }
                    }
                    16 -> uiScope.launch(Dispatchers.IO) {
                        val msg = runCatching { catalog.pullCloudSync() }.getOrElse { it.message ?: "Sync failed" }
                        withContext(Dispatchers.Main) {
                            Toast.makeText(this@MainActivity, msg, Toast.LENGTH_LONG).show()
                            applyPersistedSettingsToRuntime()
                            reloadCatalogAndUi()
                        }
                    }
                    17 -> showEngineCapabilitiesDialog()
                }
            }
            .setNegativeButton("Close", null)
            .show()
    }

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
            append("License: 100% Free & Open Source (MITNC-1.0)")
        }
        AlertDialog.Builder(this)
            .setTitle("Codec Policy & Engine Capabilities")
            .setMessage(msg)
            .setPositiveButton("Close", null)
            .show()
    }
}
