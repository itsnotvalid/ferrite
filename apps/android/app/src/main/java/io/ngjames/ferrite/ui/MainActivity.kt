// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng

package io.ngjames.ferrite.ui

import android.app.AlertDialog
import android.app.PictureInPictureParams
import android.app.UiModeManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.Editable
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
import android.widget.ArrayAdapter
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import io.ngjames.ferrite.CatalogRepository
import io.ngjames.ferrite.ChannelProgrammeRecord
import io.ngjames.ferrite.ChannelRecord
import io.ngjames.ferrite.LanDropServer
import io.ngjames.ferrite.NowPlayingItem
import io.ngjames.ferrite.player.HybridAndroidPlayer
import io.ngjames.ferrite.player.PlaybackTelemetry
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.abs

/**
 * Unified adaptive Android TV (10-foot D-pad remote) and Phone/Tablet (touch + PiP) UI:
 * - Android TV mode (`UI_MODE_TYPE_TELEVISION`): Fullscreen hardware `SurfaceView`, D-pad Up/Down & CH+/CH-
 *   instant zapping, 0–9 numeric channel entry OSD, translucent focusable Live Guide drawer, and LAN Drop portal.
 * - Phone / Tablet mode: Touch swipe-to-zap on `SurfaceView`, Picture-in-Picture (`enterPictureInPictureMode`),
 *   FTS5 instant search, EPG & Catch-up schedule dialog, and local `.m3u` SAF file importer.
 */
class MainActivity : AppCompatActivity() {

    private val uiScope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private lateinit var catalog: CatalogRepository
    private lateinit var player: HybridAndroidPlayer
    private var lanServer: LanDropServer? = null

    private var isTelevision: Boolean = false
    private var isGuideVisible: Boolean = true
    private var showHud: Boolean = true
    private var mcpAllowLan: Boolean = false
    private var mcpConfiguredPort: Int = 9876

    private var activeGroupFilter: String? = null
    private var favoritesOnly: Boolean = false
    private var searchQuery: String = ""

    private var channels: List<ChannelRecord> = emptyList()
    private var nowPlaying: Map<Long, NowPlayingItem> = emptyMap()

    // Direct programmatic cinema UI views (zero XML layout inflation overhead, 60fps on budget TV sticks)
    private lateinit var surfaceView: SurfaceView
    private lateinit var guideOverlay: LinearLayout
    private lateinit var hudTextView: TextView
    private lateinit var numericZapBadge: TextView
    private lateinit var groupListView: ListView
    private lateinit var channelListView: ListView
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

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val uiModeMgr = getSystemService(Context.UI_MODE_SERVICE) as? UiModeManager
        isTelevision = uiModeMgr?.currentModeType == Configuration.UI_MODE_TYPE_TELEVISION

        catalog = CatalogRepository(this)
        player = HybridAndroidPlayer(this).apply {
            onStateChanged = { telemetry, errMsg ->
                renderHud(telemetry, errMsg)
            }
        }

        val settings = runCatching { catalog.getSettings() }.getOrNull()
        if (settings != null) {
            showHud = settings.showDiagnosticsHud
            player.volumeLevel = settings.defaultVolume
            player.hdrPreference = settings.hdrPreference
            mcpConfiguredPort = settings.mcpPort
            mcpAllowLan = if (isTelevision) true else settings.mcpAllowLan
        } else if (isTelevision) {
            mcpAllowLan = true
        }

        setContentView(buildRootLayout())
        reloadCatalogAndUi()

        if (settings?.mcpEnabled == true) {
            setMcpServerEnabled(true, persist = false)
        }
    }

    override fun onDestroy() {
        mainHandler.removeCallbacks(mcpPollRunnable)
        lanServer?.stop()
        player.stop()
        catalog.close()
        uiScope.cancel()
        super.onDestroy()
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (!isTelevision && player.isPlaying && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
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
        // Numeric 0..9 direct channel jump on TV remotes
        if (keyCode in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 && (!isGuideVisible || !channelListView.hasFocus() && ! isEditingText())) {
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
                if (isGuideVisible && player.currentChannel != null) {
                    toggleGuideOverlay()
                    return true
                }
            }
        }
        return super.onKeyDown(keyCode, event)
    }

    private fun isEditingText(): Boolean = currentFocus is EditText

    private fun toggleGuideOverlay() {
        isGuideVisible = !isGuideVisible
        guideOverlay.visibility = if (isGuideVisible) View.VISIBLE else View.GONE
        if (isGuideVisible) {
            channelListView.requestFocus()
        }
    }

    // MARK: - Programmatic Dark Cinema Layout (TV + Phone/Tablet)

    private fun buildRootLayout(): View {
        val root = FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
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

        // Touch gestures on Phone/Tablet: tap toggles guide, double-tap pauses, vertical fling zaps channel!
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
        root.addView(surfaceView, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))

        // 2. Top-Right Diagnostics HUD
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

        // 3. Numeric Remote Channel Entry Badge ("CH 12")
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
                setMargins(dp(24), dp(24), dp(24), dp(24))
            }
        )

        // 4. Translucent Live Guide & Controls Drawer
        guideOverlay = LinearLayout(this).apply {
            orientation = if (isTelevision || resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE) {
                LinearLayout.HORIZONTAL
            } else {
                LinearLayout.VERTICAL
            }
            setPadding(dp(16), dp(16), dp(16), dp(16))
        }

        val leftRail = LinearLayout(this).apply {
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

        val actionRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(8), 0, dp(8))
        }
        actionRow.addView(makeActionButton("+ Source") { showImportDialog() })
        actionRow.addView(makeActionButton("EPG") { showEpgScheduleDialog() })
        actionRow.addView(makeActionButton("AV/HDR") { showAudioAndHdrDialog() })
        actionRow.addView(makeActionButton("HUD") {
            showHud = !showHud
            renderHud(player.telemetry, null)
        })
        val mcpBtn = makeActionButton(if (catalog.isMcpRunning) "MCP ●" else "MCP") {
            showMcpServerDialog()
        }
        mcpActionButton = mcpBtn
        actionRow.addView(mcpBtn)
        if (!isTelevision && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            actionRow.addView(makeActionButton("PiP") { enterPip() })
        }
        leftRail.addView(actionRow)

        groupListView = ListView(this).apply {
            dividerHeight = 0
        }
        leftRail.addView(groupListView, LinearLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))

        val rightPane = LinearLayout(this).apply {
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

        if (guideOverlay.orientation == LinearLayout.HORIZONTAL) {
            guideOverlay.addView(leftRail, LinearLayout.LayoutParams(dp(250), MATCH_PARENT).apply { rightMargin = dp(12) })
            guideOverlay.addView(rightPane, LinearLayout.LayoutParams(dp(420), MATCH_PARENT))
        } else {
            guideOverlay.addView(leftRail, LinearLayout.LayoutParams(MATCH_PARENT, dp(190)).apply { bottomMargin = dp(10) })
            guideOverlay.addView(rightPane, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        }

        root.addView(guideOverlay, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        return root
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
        if (!showHud || t.engineName == "IDLE") {
            hudTextView.visibility = View.GONE
            return
        }
        hudTextView.visibility = View.VISIBLE
        val res = if (t.width > 0 && t.height > 0) {
            val scan = if (t.isInterlaced) "i" else "p"
            val hdr = when {
                t.hdrBadge.isNotEmpty() && t.hdrBadge != "SDR" -> " · ${t.hdrBadge}"
                t.bitDepth > 8 -> " ${t.bitDepth}b-HDR"
                else -> ""
            }
            "${t.width}x${t.height}$scan$hdr"
        } else "—"
        val zap = t.startupMs?.let { " · Zap ${it}ms" } ?: ""
        val fb = t.fallbackReason?.let { " ($it)" } ?: ""
        hudTextView.text = buildString {
            append("${t.engineName}$zap$fb\n")
            append("VIDEO : ${t.videoCodec} · $res\n")
            if (t.engineName.startsWith("RUST")) {
                append("AUDIO : ${t.audioSummary}\n")
                append(String.format(Locale.US, "CLOCK : %.2fx PI · Buf %.0f ms\n", t.playbackRate, t.bufferedMs))
                append(String.format(Locale.US, "STREAM: %.2f Mbps · %d TS · %d CC", t.bitrateMbps, t.tsPackets, t.ccDiscontinuities))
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
        val passIn = EditText(this).apply { hint = "Password" }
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

    // MARK: - HDR Format Preference & Multi-Track PMT Audio Selector

    private fun showAudioAndHdrDialog() {
        val t = player.telemetry
        val curHdrPref = player.hdrPreference
        val activeHdr = t.hdrBadge.ifEmpty { "SDR" }
        val options = arrayOf(
            "HDR Preference: $curHdrPref (Active: $activeHdr)",
            "Switch Audio Track (${t.audioSummary})"
        )
        AlertDialog.Builder(this)
            .setTitle("Audio & HDR Options")
            .setItems(options) { _, which ->
                when (which) {
                    0 -> showHdrModePicker()
                    1 -> showAudioTrackPicker()
                }
            }
            .setNegativeButton("Close", null)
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
                runCatching { catalog.updateSettings("{\"hdrPreference\":\"$chosenCode\"}") }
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

    // MARK: - Embedded Model Context Protocol (MCP) Server Menu & Command Loop

    private fun showMcpServerDialog() {
        val box = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(14), dp(20), dp(8))
        }

        val statusLabel = TextView(this).apply {
            textSize = 13f
            typeface = Typeface.MONOSPACE
            text = if (catalog.isMcpRunning) {
                "Active Endpoint:\n${catalog.mcpEndpointUrl}"
            } else {
                "Status: Stopped (port $mcpConfiguredPort)"
            }
        }

        val enableCheck = CheckBox(this).apply {
            text = "Enable MCP Server (:$mcpConfiguredPort)"
            isChecked = catalog.isMcpRunning
        }

        val lanCheck = CheckBox(this).apply {
            text = "Allow LAN Connections (control from Mac/PC)"
            isChecked = mcpAllowLan
        }

        enableCheck.setOnCheckedChangeListener { _, checked ->
            mcpAllowLan = lanCheck.isChecked
            setMcpServerEnabled(checked, persist = true)
            statusLabel.text = if (catalog.isMcpRunning) {
                "Active Endpoint:\n${catalog.mcpEndpointUrl}"
            } else {
                "Status: Stopped (port $mcpConfiguredPort)"
            }
        }

        lanCheck.setOnCheckedChangeListener { _, allowLan ->
            mcpAllowLan = allowLan
            runCatching { catalog.updateSettings("{\"mcpAllowLan\":$allowLan}") }
            if (catalog.isMcpRunning) {
                setMcpServerEnabled(true, persist = true)
                statusLabel.text = "Active Endpoint:\n${catalog.mcpEndpointUrl}"
            }
        }

        box.addView(enableCheck)
        box.addView(lanCheck)
        box.addView(statusLabel)

        AlertDialog.Builder(this)
            .setTitle("MCP Server")
            .setView(box)
            .setNeutralButton("Copy URL") { _, _ ->
                val url = catalog.mcpEndpointUrl
                val cb = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                cb?.setPrimaryClip(ClipData.newPlainText("Ferrite MCP URL", url))
                Toast.makeText(this, "Copied $url", Toast.LENGTH_SHORT).show()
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
                    runCatching {
                        catalog.updateSettings("{\"mcpEnabled\":true,\"mcpAllowLan\":$mcpAllowLan}")
                    }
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
                runCatching { catalog.updateSettings("{\"mcpEnabled\":false}") }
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
                    if (obj.has("enginePreference") && !obj.isNull("enginePreference")) {
                        player.engineMode = when (obj.optString("enginePreference").lowercase(Locale.US)) {
                            "rust", "force_rust" -> HybridAndroidPlayer.EngineMode.FORCE_RUST
                            "native_fallback", "exoplayer" -> HybridAndroidPlayer.EngineMode.FORCE_EXOPLAYER
                            else -> HybridAndroidPlayer.EngineMode.AUTO_HYBRID
                        }
                    }
                    if (obj.has("hdrPreference") && !obj.isNull("hdrPreference")) {
                        val hdrPref = obj.optString("hdrPreference", "auto").lowercase(Locale.US)
                        if (hdrPref.isNotEmpty() && hdrPref != player.hdrPreference) {
                            player.hdrPreference = hdrPref
                            runCatching { catalog.updateSettings("{\"hdrPreference\":\"$hdrPref\"}") }
                            player.currentChannel?.let { ch ->
                                player.playChannel(ch, catalog.getStreams(ch.id), routeIndex = player.activeRouteIdx)
                            }
                        }
                    }
                    if (obj.has("audioTrackIndex") && !obj.isNull("audioTrackIndex")) {
                        player.selectAudioTrack(obj.optInt("audioTrackIndex", 0).coerceAtLeast(0))
                    }
                    if (obj.has("routeIndex") && !obj.isNull("routeIndex")) {
                        val rIdx = obj.optInt("routeIndex", 0)
                        player.currentChannel?.let { ch ->
                            player.playChannel(ch, catalog.getStreams(ch.id), routeIndex = rIdx)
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
                        player.volumeLevel = st.optDouble("defaultVolume", player.volumeLevel.toDouble()).toFloat()
                        if (st.has("hdrPreference") && !st.isNull("hdrPreference")) {
                            player.hdrPreference = st.optString("hdrPreference", player.hdrPreference)
                        }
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
}
