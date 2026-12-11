package com.mdgemu

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.pm.ActivityInfo
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.ViewGroup
import android.view.WindowManager
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.lifecycle.lifecycleScope
import androidx.compose.ui.platform.ComposeView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.facebook.react.ReactActivity
import com.facebook.react.ReactActivityDelegate
import com.facebook.react.defaults.DefaultReactActivityDelegate
import com.mdgemu.data.LogStore
import com.mdgemu.rnbridge.MdgEventSink
import com.mdgemu.rnbridge.MdgStateHub
import com.mdgemu.rnbridge.MdgStateHolder
import com.mdgemu.ui.screens.GameScreen

/**
 * Activity única do app — agora hospeda o shell React Native.
 *
 * - Shell (biblioteca, configurações, etc.): React Native 0.89 (bridgeless),
 *   renderizado pelo ReactRootView do [ReactActivity].
 * - Jogo: tela nativa (Compose) em um container sobre o RN — a
 *   [GameScreen] atual é hospedada como está (SurfaceView, overlays de
 *   controles e drawer em tempo real), controlada pela ponte
 *   (`MdgBridge.startGame`/`exitGame`).
 *
 * Ciclo de vida preservado: `configChanges` evita recriar a Activity na
 * rotação; a sessão nativa vive no `GameSession` (ViewModel), fora da
 * composição; pausa automática em `onPause`; gamepad físico roteado ao
 * `AppViewModel` quando habilitado.
 */
class MainActivity : ReactActivity() {

    private val viewModel: AppViewModel by viewModels()

    /** Hub que empurra snapshots de estado para o RN.
     *
     * `by lazy` é obrigatório: o inicializador de campo roda durante o
     * `<init>` da Activity, antes de ela estar anexada à Application — e
     * tocar `viewModel` (`by viewModels()`) nesse ponto lança
     * `IllegalStateException: You can't request ViewModel before onCreate
     * call` (crash de boot visto no dispositivo). O primeiro acesso acontece
     * em `onCreate` (`stateHub.attach`), já com a Activity anexada.
     */
    val stateHub: MdgStateHub by lazy {
        MdgStateHub(scope = lifecycleScope, viewModel = viewModel)
    }

    /** Container nativo do jogo (acima do ReactRootView), GONE por padrão. */
    private var gameContainer: ComposeView? = null

    // --- Seletores (SAF/galeria) registrados no ciclo da Activity ------------

    private var folderCallback: ((Uri?) -> Unit)? = null
    private var coverCallback: ((Uri?) -> Unit)? = null
    private var driverCallback: ((Uri?) -> Unit)? = null

    private val folderPicker: ActivityResultLauncher<Uri?> =
        registerForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
            val callback = folderCallback
            folderCallback = null
            if (uri != null) {
                val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                try {
                    contentResolver.takePersistableUriPermission(uri, flags)
                } catch (_: SecurityException) {
                    try {
                        contentResolver.takePersistableUriPermission(
                            uri,
                            Intent.FLAG_GRANT_READ_URI_PERMISSION,
                        )
                    } catch (error: SecurityException) {
                        LogStore.log("saf", "permissão persistente negada: ${error.message}")
                    }
                }
                LogStore.log("saf", "pasta selecionada: ${uri.lastPathSegment}")
                // Mesma sequência do app atual: a escolha entra no ViewModel.
                viewModel.onFolderChosen(uri)
            }
            callback?.invoke(uri)
        }

    private val coverPicker: ActivityResultLauncher<String> =
        registerForActivityResult(ActivityResultContracts.GetContent()) { uri ->
            val callback = coverCallback
            coverCallback = null
            callback?.invoke(uri)
        }

    private val driverPicker: ActivityResultLauncher<Array<String>> =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            val callback = driverCallback
            driverCallback = null
            if (uri != null) {
                try {
                    contentResolver.takePersistableUriPermission(
                        uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION,
                    )
                } catch (_: SecurityException) {
                    // Leitura transitória basta para instalar o driver.
                }
            }
            callback?.invoke(uri)
        }

    fun launchFolderPicker(initial: Uri?, onResult: (Uri?) -> Unit) {
        folderCallback = onResult
        folderPicker.launch(initial)
    }

    fun launchCoverPicker(onResult: (Uri?) -> Unit) {
        coverCallback = onResult
        coverPicker.launch("image/*")
    }

    fun launchDriverPicker(onResult: (Uri?) -> Unit) {
        driverCallback = onResult
        driverPicker.launch(arrayOf("application/zip", "application/octet-stream"))
    }

    // --- Ciclo de vida -------------------------------------------------------

    @SuppressLint("SourceLockedOrientationActivity")
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT

        // Container do jogo: acima do ReactRootView (content view do RN).
        val content = findViewById<ViewGroup>(android.R.id.content)
        val container = ComposeView(this).apply {
            visibility = android.view.View.GONE
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT,
            )
            isClickable = true
            isFocusable = true
        }
        content.addView(container)
        gameContainer = container

        // Observa os estados e empurra snapshots para o RN.
        stateHub.attach { this }
        stateHub.onSnapshot = { json ->
            MdgEventSink.emit("mdgState", json.toString())
        }
        stateHub.emitNow()
    }

    override fun onDestroy() {
        stateHub.detach()
        if (isFinishing) {
            viewModel.exitGame()
        }
        super.onDestroy()
    }

    /** Acesso da ponte ao ViewModel (o módulo nativo usa). */
    fun viewModelOrNull(): AppViewModel? = if (isFinishing) null else viewModel

    // --- Jogo (hospedado nativamente) ----------------------------------------

    /**
     * Chamado pela ponte (`MdgBridge.startGame`): prepara a sessão e mostra
     * a tela nativa do jogo sobre o shell RN. O modo paisagem/imersivo é
     * ativado pela própria [GameScreen] (onGameMode).
     */
    fun startGameFromRn(game: GameEntry) {
        viewModel.selectGame(game)
        viewModel.prepareGame(game)
        showGameHost()
    }

    /** Chamado pela ponte (`MdgBridge.exitGame`): encerra e volta ao shell. */
    fun exitGameFromRn() {
        viewModel.exitGame()
        hideGameHost(notifyJs = false)
    }

    private fun showGameHost() {
        val container = gameContainer ?: return
        if (container.visibility == android.view.View.VISIBLE) return
        container.setContent {
            GameScreen(
                viewModel = viewModel,
                onGameMode = ::setGameMode,
                onExit = ::handleGameExit,
            )
        }
        container.visibility = android.view.View.VISIBLE
        container.requestFocus()
        MdgStateHolder.gameHostVisible = true
        stateHub.emitNow()
    }

    private fun hideGameHost(notifyJs: Boolean) {
        val container = gameContainer ?: return
        if (container.visibility == android.view.View.GONE && !notifyJs) return
        container.disposeComposition()
        container.visibility = android.view.View.GONE
        MdgStateHolder.gameHostVisible = false
        if (notifyJs) {
            MdgEventSink.emitEvent("gameExited")
        }
        stateHub.emitNow()
    }

    /** onExit da [GameScreen] (erro, fim ou Sair no drawer). */
    private fun handleGameExit() {
        hideGameHost(notifyJs = true)
    }

    override fun onPause() {
        if (viewModel.gameSession.state is GameRuntimeState.Running) {
            viewModel.pauseGame()
        }
        super.onPause()
    }

    // --- Gamepad físico ------------------------------------------------------

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (!viewModel.settings.value.gamepadEnabled) return super.onKeyDown(keyCode, event)
        val control = GamepadInput.controlFor(event.keyCode) ?: return super.onKeyDown(keyCode, event)
        viewModel.sendGamepadInput(control, true)
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (!viewModel.settings.value.gamepadEnabled) return super.onKeyUp(keyCode, event)
        val control = GamepadInput.controlFor(event.keyCode) ?: return super.onKeyUp(keyCode, event)
        viewModel.sendGamepadInput(control, false)
        return true
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!viewModel.settings.value.gamepadEnabled) return super.onGenericMotionEvent(event)
        if (event.source and InputDevice.SOURCE_JOYSTICK != InputDevice.SOURCE_JOYSTICK) {
            return super.onGenericMotionEvent(event)
        }
        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)
        viewModel.sendGamepadInput(EmuInput.DPAD_LEFT, hatX < -0.5f)
        viewModel.sendGamepadInput(EmuInput.DPAD_RIGHT, hatX > 0.5f)
        viewModel.sendGamepadInput(EmuInput.DPAD_UP, hatY < -0.5f)
        viewModel.sendGamepadInput(EmuInput.DPAD_DOWN, hatY > 0.5f)
        val l = event.getAxisValue(MotionEvent.AXIS_LTRIGGER)
        val r = event.getAxisValue(MotionEvent.AXIS_RTRIGGER)
        viewModel.sendGamepadInput(EmuInput.SHOULDER_L, l > 0.5f)
        viewModel.sendGamepadInput(EmuInput.SHOULDER_R, r > 0.5f)
        // Analógicos físicos: mesmos eixos/zona morta do virtual (ver EmuInput).
        sendStickAxis(
            EmuInput.STICK_LEFT,
            event.getAxisValue(MotionEvent.AXIS_X),
            event.getAxisValue(MotionEvent.AXIS_Y),
        )
        sendStickAxis(
            EmuInput.STICK_RIGHT,
            event.getAxisValue(MotionEvent.AXIS_Z),
            event.getAxisValue(MotionEvent.AXIS_RZ),
        )
        return true
    }

    // Último par emitido por analógico físico; só reenvia quando muda.
    private var lastLeftAxis = 0f to 0f
    private var lastRightAxis = 0f to 0f

    private fun sendStickAxis(stick: Int, rawX: Float, rawY: Float) {
        val (x, y) = EmuInput.axisWithDeadZone(rawX, rawY)
        val quantized = EmuInput.quantizeAxis(x) to EmuInput.quantizeAxis(y)
        val last = if (stick == EmuInput.STICK_LEFT) lastLeftAxis else lastRightAxis
        if (quantized != last) {
            if (stick == EmuInput.STICK_LEFT) lastLeftAxis = quantized else lastRightAxis = quantized
            viewModel.sendGamepadAxis(stick, quantized.first, quantized.second)
        }
    }

    /**
     * Alterna entre modo app (retrato, barras visíveis) e modo jogo
     * (paisagem, imersivo, tela ligada, recorte shortEdges).
     */
    @SuppressLint("SourceLockedOrientationActivity")
    private fun setGameMode(active: Boolean) {
        requestedOrientation = if (active) {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        } else {
            ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        }

        val controller = WindowCompat.getInsetsController(window, window.decorView)
        if (active) {
            controller.systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsetsCompat.Type.systemBars())
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
            controller.show(WindowInsetsCompat.Type.systemBars())
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            val attributes = window.attributes
            attributes.layoutInDisplayCutoutMode = if (active) {
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            } else {
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
            }
            window.attributes = attributes
        }
    }

    // --- Delegate RN ---------------------------------------------------------

    override fun getMainComponentName(): String = "mdgemu"

    override fun createReactActivityDelegate(): ReactActivityDelegate =
        DefaultReactActivityDelegate(this, mainComponentName)
}
