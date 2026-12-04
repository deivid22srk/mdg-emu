package com.mdgemu

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.View
import android.view.WindowManager
import android.widget.ArrayAdapter
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.recyclerview.widget.LinearLayoutManager
import com.mdgemu.databinding.ActivityMainBinding
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Tela principal.
 *
 * Responsabilidades:
 * 1. Pedir acesso à pasta do jogo (SAF) e persistir a URI.
 * 2. Criar a [android.view.SurfaceView] e entregar o [Surface] ao Rust por JNI.
 * 3. Mostrar/ocultar os controles touch e o painel de configurações.
 * 4. Encaminhar entrada de gamepad físico para o núcleo.
 *
 * O loop do jogo roda em uma thread dedicada, porque [NativeBridge.nativeStart]
 * bloqueia. Toda atualização de UI volta para a main thread via [Handler].
 */
class MainActivity : AppCompatActivity(), SurfaceHolder.Callback {

    private lateinit var binding: ActivityMainBinding
    private lateinit var prefs: GamePreferences
    private val mainHandler = Handler(Looper.getMainLooper())

    /** Thread que roda o loop nativo. */
    private var emuThread: Thread? = null
    private val running = AtomicBoolean(false)

    /**
     * Geração da tentativa de start. Cada chamada de [startGame] incrementa isto
     * e os callbacks atrasados da geração anterior são ignorados (evita que um
     * `postDelayed` antigo esconda/mostre a UI por cima de um start novo).
     */
    private var startGeneration = 0

    /** Superfície atual, guardada para avisar o Rust em mudanças. */
    private var currentSurface: Surface? = null

    /** Lista de jogos detectados e o adaptador com capas. */
    private lateinit var gameAdapter: GameAdapter
    private val scanExecutor = Executors.newSingleThreadExecutor()

    /** Último `.exe` escolhido (relativo à raiz), para reiniciar. */
    private var selectedExe: String? = null

    /** Overlay de estatísticas (FPS, instruções). */
    private val statsHandler = Handler(Looper.getMainLooper())
    private var lastFrameCount = 0L
    private var lastFpsTime = 0L
    private var currentFps = 0
    private val statsRunnable = object : Runnable {
        override fun run() {
            if (!running.get()) return
            updateStats()
            statsHandler.postDelayed(this, STATS_INTERVAL_MS)
        }
    }

    // --- Seleção de pasta (SAF) --------------------------------------------

    private val openTree =
        registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
            if (uri == null) return@registerForActivityResult

            // Torna o acesso durável: sobrevive a reinícios.
            val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or
                Intent.FLAG_GRANT_WRITE_URI_PERMISSION
            try {
                contentResolver.takePersistableUriPermission(uri, flags)
            } catch (_: SecurityException) {
                // Alguns provedores não oferecem escrita; o read já basta.
                try {
                    contentResolver.takePersistableUriPermission(
                        uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION,
                    )
                } catch (_: SecurityException) {
                    // Segue mesmo assim; a permissão pode já estar concedida.
                }
            }

            prefs.gameFolderUri = uri.toString()
            loadLibrary(uri)
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)
        prefs = GamePreferences(this)

        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        binding.surfaceView.holder.addCallback(this)

        setupLibrary()
        setupControls()
        setupSettings()
        setupButtons()
        requestLegacyStorageIfNeeded()

        // Se já houver pasta + jogo salvos, abre direto na Surface e inicia.
        val saved = prefs.gameFolder
        val lastExe = prefs.lastExe
        if (saved != null && lastExe != null && NativeBridge.isAvailable) {
            selectedExe = lastExe
            // Mostra a superfície imediatamente (mesmo antes de renderizar).
            binding.startOverlay.visibility = View.GONE
            binding.controlsRoot.visibility = View.VISIBLE
            binding.statsOverlay.visibility = View.VISIBLE
            // Inicia quando a superfície existir.
            binding.surfaceView.post { startGame(saved, lastExe) }
        } else if (saved != null && NativeBridge.isAvailable) {
            loadLibrary(saved)
        } else if (!NativeBridge.isAvailable) {
            showNativeMissing()
        } else {
            showEmptyLibrary()
        }
    }

    // --- Biblioteca de jogos -------------------------------------------------

    private fun setupLibrary() {
        gameAdapter = GameAdapter(emptyList()) { game -> onGameClicked(game) }
        binding.gameList.layoutManager = LinearLayoutManager(this)
        binding.gameList.adapter = gameAdapter
    }

    /** Varre a pasta escolhida e popula a lista com capas. */
    private fun loadLibrary(uri: Uri) {
        binding.startOverlay.visibility = View.VISIBLE
        binding.controlsRoot.visibility = View.GONE
        binding.loadingOverlay.visibility = View.GONE
        binding.settingsPanel.visibility = View.GONE
        binding.scrimSettings.visibility = View.GONE
        binding.emptyState.visibility = View.GONE
        binding.gameList.visibility = View.VISIBLE
        binding.textStartSubtitle.text = getString(R.string.library_scanning)

        scanExecutor.execute {
            val tree = GameFolder.fromTree(this, uri)
            val games = if (tree != null && tree.canRead()) {
                GameScanner.scan(this, uri)
            } else {
                emptyList()
            }
            mainHandler.post {
                if (isFinishing) return@post
                gameAdapter.submit(games)
                binding.textStartSubtitle.text = if (games.isEmpty()) {
                    getString(R.string.library_empty)
                } else {
                    getString(R.string.library_subtitle)
                }
                binding.gameList.visibility = if (games.isEmpty()) View.GONE else View.VISIBLE
                binding.emptyState.visibility = if (games.isEmpty()) View.VISIBLE else View.GONE
            }
        }
    }

    private fun showEmptyLibrary() {
        binding.startOverlay.visibility = View.VISIBLE
        binding.controlsRoot.visibility = View.GONE
        binding.loadingOverlay.visibility = View.GONE
        binding.settingsPanel.visibility = View.GONE
        binding.scrimSettings.visibility = View.GONE
        binding.gameList.visibility = View.GONE
        binding.emptyState.visibility = View.VISIBLE
        binding.textStartSubtitle.text = getString(R.string.library_subtitle)
    }

    /** Inicia o jogo tocado. Monta o caminho `raiz/relativo`. */
    private fun onGameClicked(game: GameEntry) {
        val uri = prefs.gameFolder ?: return
        selectedExe = game.relativeExe
        startGame(uri, game.relativeExe)
        prefs.lastExe = game.relativeExe
    }

    // --- Ciclo de vida -------------------------------------------------------

    override fun onResume() {
        super.onResume()
        hideSystemBars()
        if (running.get()) NativeBridge.nativeResume()
    }

    override fun onPause() {
        if (running.get()) NativeBridge.nativePause()
        super.onPause()
    }

    override fun onDestroy() {
        stopGame()
        super.onDestroy()
    }

    // --- Fluxo de início -----------------------------------------------------

    private fun setupButtons() {
        binding.btnChooseFolder.setOnClickListener { openFolderPicker() }
        binding.btnEmptyChoose.setOnClickListener { openFolderPicker() }
        binding.btnSettings.setOnClickListener { showSettings() }
        binding.scrimSettings.setOnClickListener { hideSettings() }
        binding.btnCloseSettings.setOnClickListener { hideSettings() }
        binding.btnChangeFolder.setOnClickListener {
            hideSettings()
            openFolderPicker()
        }
    }

    private fun openFolderPicker() {
        openTree.launch(prefs.gameFolder)
    }

    private fun startGame(uri: Uri, relativeExe: String) {
        if (!NativeBridge.isAvailable) {
            showNativeMissing()
            return
        }
        if (running.get()) return

        // Confere se a pasta é realmente acessível (permissão persistida ok).
        val tree = GameFolder.fromTree(this, uri)
        if (tree == null || !tree.canRead()) {
            showError(
                getString(R.string.error_folder_title),
                getString(R.string.error_folder_message),
            )
            showEmptyLibrary()
            return
        }

        // Estado inicial do start: esconde a biblioteca, mostra a superfície e o
        // overlay de estatísticas. O loading fica visível por um instante curto.
        //
        // IMPORTANTE: [NativeBridge.nativeStart] BLOQUEIA enquanto o loop do jogo
        // roda. Portanto NÃO podemos esconder o loading só quando ele retorna —
        // num jogo que trava/não renderiza, ele nunca retorna e o loading cobriria
        // a Surface para sempre (o bug do "Preparando o emulador…").
        hideLibrary()
        binding.controlsRoot.visibility = View.VISIBLE
        binding.statsOverlay.visibility = View.VISIBLE
        binding.loadingOverlay.visibility = View.VISIBLE
        binding.textLoading.text = getString(R.string.loading_preparing)

        val fps = prefs.fpsLimit
        val res = prefs.resolution
        // O Rust recebe o caminho do .exe relativo à raiz da tree (o VFS resolve
        // `C:\<subpath>` a partir da pasta escolhida).
        val gamePath = relativeExe.replace('\\', '/')

        val generation = ++startGeneration
        val started = AtomicBoolean(false)
        running.set(true)
        binding.statsOverlay.visibility = View.VISIBLE
        statsHandler.removeCallbacks(statsRunnable)
        lastFrameCount = 0
        lastFpsTime = System.currentTimeMillis()
        statsHandler.post(statsRunnable)

        // Núcleo vivo assim que o loop nativo começa: esconde o loading e deixa
        // a Surface + FPS à mostra, MESMO sem o jogo renderizar. Feito na main
        // thread; é uma atualização de UI, não bloqueia nada.
        val revealGame = Runnable {
            if (generation == startGeneration && running.get()) {
                binding.loadingOverlay.visibility = View.GONE
            }
        }
        // A thread do emulador já foi iniciada: agenda a revelação num atraso
        // curto, sem depender de `nativeStart` retornar.
        mainHandler.postDelayed(revealGame, LOADING_REVEAL_DELAY_MS)

        emuThread = Thread({
            val surface = currentSurface
            val ok = if (surface == null) {
                false
            } else {
                started.set(true)
                try {
                    NativeBridge.nativeStart(surface, gamePath, fps, res.width, res.height)
                } catch (t: Throwable) {
                    false
                }
            }
            mainHandler.post {
                // Ignora callbacks de uma geração antiga (start superado/encerrado).
                if (generation != startGeneration) return@post
                if (!ok) {
                    // Falha real: o núcleo nunca começou. Cancela a revelação
                    // agendada, reexibe o loading como erro e volta à biblioteca.
                    started.set(false)
                    running.set(false)
                    statsHandler.removeCallbacks(statsRunnable)
                    mainHandler.removeCallbacks(revealGame)
                    binding.loadingOverlay.visibility = View.GONE
                    binding.statsOverlay.visibility = View.GONE
                    binding.controlsRoot.visibility = View.GONE
                    showError(
                        getString(R.string.error_start_title),
                        getString(R.string.error_start_message),
                    )
                    // Volta para a biblioteca (revarre a pasta e repopula a lista).
                    loadLibrary(uri)
                } else {
                    // O loop terminou sozinho (ex.: jogo encerrou). Se a revelação
                    // ainda não aconteceu, aplique-a; depois ajusta o estado.
                    if (started.get()) {
                        binding.loadingOverlay.visibility = View.GONE
                    }
                    if (running.get()) {
                        stopGame()
                    }
                }
            }
        }, "mdg-emu-loop").also { it.start() }
    }

    /** Esconde a biblioteca (startOverlay). */
    private fun hideLibrary() {
        binding.startOverlay.visibility = View.GONE
    }

    private fun stopGame() {
        // Invalida callbacks pendentes desta geração (reveal/erro atrasados).
        startGeneration++
        if (!running.getAndSet(false)) return
        statsHandler.removeCallbacks(statsRunnable)
        try {
            NativeBridge.nativeStop()
        } catch (_: Throwable) {
        }
        emuThread?.join(2_000)
        emuThread = null
        binding.loadingOverlay.visibility = View.GONE
        binding.statsOverlay.visibility = View.GONE
    }

    // --- Overlay de estatísticas ----------------------------------------------

    /**
     * Atualiza FPS e contadores a cada [STATS_INTERVAL_MS]. O FPS é derivado do
     * delta de quadros nativos; mesmo sem renderização real, o núcleo conta os
     * quadros para manter o indicador vivo. Também chama [NativeBridge.nativeFrameTick]
     * quando o jogo corre em modo ocioso.
     */
    private fun updateStats() {
        val stats = try {
            NativeBridge.nativeStats()
        } catch (_: Throwable) {
            longArrayOf(0, 0, 0)
        }
        val instructions = if (stats.isNotEmpty()) stats[0] else 0
        val frames = if (stats.size > 1) stats[1] else 0
        val mode = if (stats.size > 2) stats[2] else 0

        // Mantém o contador vivo mesmo quando o núcleo está ocioso.
        try {
            NativeBridge.nativeFrameTick()
        } catch (_: Throwable) {
        }

        val now = System.currentTimeMillis()
        val dt = now - lastFpsTime
        if (dt >= STATS_INTERVAL_MS) {
            currentFps = (((frames - lastFrameCount) * 1000) / dt).toInt().coerceAtLeast(0)
            lastFrameCount = frames
            lastFpsTime = now
        }

        val modeLabel = getString(
            if (mode == 1L) R.string.stats_mode_jit else R.string.stats_mode_interp
        )
        binding.textFps.text = getString(R.string.stats_fps, currentFps, modeLabel)
        binding.textStats.text = getString(
            R.string.stats_detail,
            formatCount(instructions),
            selectedExe ?: "-",
        )
    }

    companion object {
        /** Intervalo de atualização do overlay de estatísticas. */
        private const val STATS_INTERVAL_MS = 500L

        /**
         * Atraso para esconder o "Preparando o emulador…" depois de a thread do
         * loop nativo ser iniciada. `nativeStart` bloqueia, então não podemos
         * esperar ele retornar; este atraso dá tempo de o núcleo subir a Surface
         * sem piscar a tela se ele falhar imediatamente.
         */
        private const val LOADING_REVEAL_DELAY_MS = 800L
    }

    /** "1.2M", "345k", "123". */
    private fun formatCount(n: Long): String = when {
        n >= 1_000_000 -> String.format("%.1fM", n / 1_000_000.0)
        n >= 1_000 -> String.format("%.0fk", n / 1_000.0)
        else -> n.toString()
    }

    // --- SurfaceHolder.Callback ---------------------------------------------

    override fun surfaceCreated(holder: SurfaceHolder) {
        currentSurface = holder.surface
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        currentSurface = holder.surface
        if (running.get()) {
            NativeBridge.nativeSurfaceChanged(holder.surface, width, height)
        }
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        // Solta a swapchain ANTES de a superfície sumir.
        if (running.get()) {
            try {
                NativeBridge.nativeSurfaceDestroyed()
            } catch (_: Throwable) {
            }
        }
        currentSurface = null
    }

    // --- Controles touch -----------------------------------------------------

    private fun setupControls() {
        // D-Pad
        bindHoldControl(binding.dpadUp, EmuInput.DPAD_UP)
        bindHoldControl(binding.dpadDown, EmuInput.DPAD_DOWN)
        bindHoldControl(binding.dpadLeft, EmuInput.DPAD_LEFT)
        bindHoldControl(binding.dpadRight, EmuInput.DPAD_RIGHT)

        // Botões de face
        bindHoldControl(binding.btnA, EmuInput.BUTTON_A)
        bindHoldControl(binding.btnB, EmuInput.BUTTON_B)
        bindHoldControl(binding.btnX, EmuInput.BUTTON_X)
        bindHoldControl(binding.btnY, EmuInput.BUTTON_Y)

        // Sistema e gatilhos
        bindHoldControl(binding.btnStart, EmuInput.START)
        bindHoldControl(binding.btnSelect, EmuInput.SELECT)
        bindHoldControl(binding.btnShoulderL, EmuInput.SHOULDER_L)
        bindHoldControl(binding.btnShoulderR, EmuInput.SHOULDER_R)
    }

    /**
     * Envia `pressed=true` ao tocar e `pressed=false` ao soltar. Usa um
     * OnTouchListener para capturar o "solta" mesmo que o dedo saia do botão.
     */
    private fun bindHoldControl(view: View, controlId: Int) {
        view.setOnTouchListener { v, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    v.isPressed = true
                    sendInput(controlId, true)
                    true
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    v.isPressed = false
                    sendInput(controlId, false)
                    v.performClick()
                    true
                }
                else -> false
            }
        }
    }

    private fun sendInput(controlId: Int, pressed: Boolean) {
        if (!running.get()) return
        try {
            NativeBridge.nativeInput(controlId, pressed)
        } catch (_: Throwable) {
        }
    }

    // --- Gamepad físico ------------------------------------------------------

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        val id = keyToControl(event.keyCode) ?: return super.onKeyDown(keyCode, event)
        sendInput(id, true)
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        val id = keyToControl(event.keyCode) ?: return super.onKeyUp(keyCode, event)
        sendInput(id, false)
        return true
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.source and InputDevice.SOURCE_JOYSTICK != InputDevice.SOURCE_JOYSTICK) {
            return super.onGenericMotionEvent(event)
        }
        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)
        sendInput(EmuInput.DPAD_LEFT, hatX < -0.5f)
        sendInput(EmuInput.DPAD_RIGHT, hatX > 0.5f)
        sendInput(EmuInput.DPAD_UP, hatY < -0.5f)
        sendInput(EmuInput.DPAD_DOWN, hatY > 0.5f)

        val l = event.getAxisValue(MotionEvent.AXIS_LTRIGGER)
        val r = event.getAxisValue(MotionEvent.AXIS_RTRIGGER)
        sendInput(EmuInput.SHOULDER_L, l > 0.5f)
        sendInput(EmuInput.SHOULDER_R, r > 0.5f)
        return true
    }

    /** Mapeia um [KeyEvent] de gamepad para um controle do emulador. */
    private fun keyToControl(keyCode: Int): Int? = when (keyCode) {
        KeyEvent.KEYCODE_DPAD_UP -> EmuInput.DPAD_UP
        KeyEvent.KEYCODE_DPAD_DOWN -> EmuInput.DPAD_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> EmuInput.DPAD_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> EmuInput.DPAD_RIGHT
        KeyEvent.KEYCODE_BUTTON_A -> EmuInput.BUTTON_A
        KeyEvent.KEYCODE_BUTTON_B -> EmuInput.BUTTON_B
        KeyEvent.KEYCODE_BUTTON_X -> EmuInput.BUTTON_X
        KeyEvent.KEYCODE_BUTTON_Y -> EmuInput.BUTTON_Y
        KeyEvent.KEYCODE_BUTTON_START -> EmuInput.START
        KeyEvent.KEYCODE_BUTTON_SELECT -> EmuInput.SELECT
        KeyEvent.KEYCODE_BUTTON_L1 -> EmuInput.SHOULDER_L
        KeyEvent.KEYCODE_BUTTON_R1 -> EmuInput.SHOULDER_R
        else -> null
    }

    // --- Configurações (só FPS e resolução) ---------------------------------

    private fun setupSettings() {
        val fpsValues = listOf(30, 60, 90, 120)
        binding.spinnerFps.adapter = ArrayAdapter(
            this,
            android.R.layout.simple_spinner_dropdown_item,
            fpsValues.map { it.toString() },
        )
        binding.spinnerFps.setSelection(
            fpsValues.indexOf(prefs.fpsLimit).coerceAtLeast(0),
        )
        binding.spinnerFps.onItemSelectedListener =
            SimpleItemSelectedListener { position ->
                val fps = fpsValues[position]
                prefs.fpsLimit = fps
                if (running.get()) {
                    try {
                        NativeBridge.nativeSetFpsLimit(fps)
                    } catch (_: Throwable) {
                    }
                }
            }

        val resolutions = Resolution.entries
        binding.spinnerResolution.adapter = ArrayAdapter(
            this,
            android.R.layout.simple_spinner_dropdown_item,
            resolutions.map { resolutionLabel(it) },
        )
        binding.spinnerResolution.setSelection(resolutions.indexOf(prefs.resolution).coerceAtLeast(0))
        binding.spinnerResolution.onItemSelectedListener =
            SimpleItemSelectedListener { position ->
                val res = resolutions[position]
                prefs.resolution = res
                if (running.get()) {
                    try {
                        NativeBridge.nativeResize(res.width, res.height)
                    } catch (_: Throwable) {
                    }
                }
            }
    }

    private fun resolutionLabel(res: Resolution): String = when (res) {
        Resolution.NATIVE -> getString(R.string.settings_resolution_native)
        Resolution.P720 -> getString(R.string.settings_resolution_720p)
        Resolution.P540 -> getString(R.string.settings_resolution_540p)
        Resolution.P480 -> getString(R.string.settings_resolution_480p)
    }

    private fun showSettings() {
        if (!running.get()) return
        binding.settingsPanel.visibility = View.VISIBLE
        binding.scrimSettings.visibility = View.VISIBLE
    }

    private fun hideSettings() {
        binding.settingsPanel.visibility = View.GONE
        binding.scrimSettings.visibility = View.GONE
    }

    // --- Overlays e erros ----------------------------------------------------

    private fun showNativeMissing() {
        showEmptyLibrary()
        Toast.makeText(this, R.string.error_no_native_title, Toast.LENGTH_LONG).show()
        // O usuário ainda pode tocar em "escolher pasta"; o start avisa de novo.
        binding.btnChooseFolder.setOnClickListener {
            showError(
                getString(R.string.error_no_native_title),
                getString(R.string.error_no_native_message),
            )
        }
        binding.btnEmptyChoose.setOnClickListener {
            showError(
                getString(R.string.error_no_native_title),
                getString(R.string.error_no_native_message),
            )
        }
    }

    // --- Imersivo ------------------------------------------------------------

    private fun hideSystemBars() {
        val controller = WindowInsetsControllerCompat(window, binding.root)
        controller.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller.hide(WindowInsetsCompat.Type.systemBars())
    }

    // --- Permissão de armazenamento (opcional, legado) -----------------------

    /** Pedido de READ_EXTERNAL_STORAGE: opcional e só até a API 28. */
    private val requestStorage =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { /* opcional */ }

    /**
     * O fluxo normal usa o SAF (sem permissão). Esta permissão só serve para um
     * modo de caminho bruto em Android antigo; negá-la não impede o app.
     */
    private fun requestLegacyStorageIfNeeded() {
        if (Build.VERSION.SDK_INT > Build.VERSION_CODES.P) return
        val granted = ContextCompat.checkSelfPermission(
            this,
            Manifest.permission.READ_EXTERNAL_STORAGE,
        ) == PackageManager.PERMISSION_GRANTED
        if (!granted) {
            requestStorage.launch(Manifest.permission.READ_EXTERNAL_STORAGE)
        }
    }

    private fun showError(title: String, message: String) {
        AlertDialog.Builder(this)
            .setTitle(title)
            .setMessage(message)
            .setPositiveButton(R.string.button_ok, null)
            .show()
    }
}

/** Listener de Spinner com lambda só para o item selecionado. */
private class SimpleItemSelectedListener(
    private val onSelected: (Int) -> Unit,
) : android.widget.AdapterView.OnItemSelectedListener {
    override fun onItemSelected(
        parent: android.widget.AdapterView<*>?,
        view: View?,
        position: Int,
        id: Long,
    ) = onSelected(position)

    override fun onNothingSelected(parent: android.widget.AdapterView<*>?) = Unit
}
