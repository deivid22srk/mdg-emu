package com.mdgemu

import android.annotation.SuppressLint
import android.content.pm.ActivityInfo
import android.hardware.input.InputManager
import android.os.Build
import android.os.Bundle
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.mdgemu.ui.MdgApp
import com.mdgemu.ui.theme.MdgTheme

/**
 * Activity única do app.
 *
 * - Telas do app: retrato em telefones. Em telas grandes (>= 600dp) o Android
 *   16 ignora a orientação; a UI Compose é adaptativa e não quebra.
 * - Jogo: entra em paisagem `sensorLandscape`, esconde as barras do sistema,
 *   usa shortEdges no recorte e mantém a tela ligada. Ao sair, restaura tudo.
 * - `configChanges` no manifesto evita recriar a Activity na rotação; a sessão
 *   nativa vive no `GameSession` (ViewModel), fora da composição.
 */
class MainActivity : ComponentActivity() {

    private val viewModel: AppViewModel by viewModels()

    @SuppressLint("SourceLockedOrientationActivity")
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT

        // Gamepad físico conectando/desconectando: atualiza o fluxo que
        // esconde o overlay virtual e lista os controles (sem polling).
        inputManager.registerInputDeviceListener(deviceListener, null)

        setContent {
            val settings = viewModel.settings.collectAsStateWithLifecycle().value
            MdgTheme(settings) {
                Surface(modifier = Modifier.fillMaxSize()) {
                    MdgApp(
                        viewModel = viewModel,
                        onGameMode = ::setGameMode,
                    )
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        // O jogo só retoma quando o usuário toca em "Retomar" (evita susto).
    }

    override fun onPause() {
        if (viewModel.gameSession.state is GameRuntimeState.Running) {
            viewModel.pauseGame()
        }
        super.onPause()
    }

    override fun onDestroy() {
        inputManager.unregisterInputDeviceListener(deviceListener)
        if (isFinishing) {
            viewModel.exitGame()
        }
        super.onDestroy()
    }

    // --- Gamepad físico ------------------------------------------------------
    //
    // Dois modos, sem misturar:
    // - Jogo rodando e UI sem capturar: o pad vai para o guest (o de
    //   sempre — nada muda no comportamento do jogo).
    // - Qualquer outro caso (biblioteca, configurações, drawer do jogo
    //   aberto, diálogo aberto, jogo pausado): o pad opera a UI. O
    //   D-pad e as setas movem o foco pelo framework (Compose); A
    //   confirma e B volta, traduzidos aqui porque o Compose não trata
    //   KEYCODE_BUTTON_A/B como confirmação/voltar por conta própria.
    //   Antes, a Activity engolia TODAS as teclas do pad e mandava para
    //   o guest mesmo sem jogo rodando — o pad não operava nenhuma tela.

    private val inputManager by lazy { getSystemService(InputManager::class.java) }

    private val deviceListener = object : InputManager.InputDeviceListener {
        override fun onInputDeviceAdded(deviceId: Int) = viewModel.refreshGamepads()
        override fun onInputDeviceRemoved(deviceId: Int) = viewModel.refreshGamepads()
        override fun onInputDeviceChanged(deviceId: Int) = viewModel.refreshGamepads()
    }

    /** O pad vai para o guest só com o jogo rodando e sem a UI o capturar. */
    private fun routeToGuest(): Boolean =
        GamepadInput.routeToGuest(
            gamepadEnabled = viewModel.settings.value.gamepadEnabled,
            gameRunning = viewModel.gameSession.state is GameRuntimeState.Running,
            uiCapture = viewModel.gamepadUiCapture.value,
        )

    /**
     * Tecla de gamepad em modo guest é capturada AQUI, antes da View: o
     * `onKeyDown` só roda depois que a View tentou consumir o evento — se
     * um botão da tela do jogo estivesse focado (toque ou D-pad no modo
     * UI), o Compose moveria o foco e o guest nunca veria o D-pad. No
     * modo UI, o evento segue o despacho normal (a View tenta primeiro;
     * o [onKeyDown]/[onKeyUp] abaixo só traduz o que sobrar).
     */
    // O super.dispatchKeyEvent é RestrictedApi (grupo androidx): a
    // restrição mira chamadores externos, não a subclasse chamando a
    // sua própria implementação no override — é o único jeito de manter
    // o despacho normal (janela → views → onKeyDown, incluindo o back
    // dispatcher) interceptando antes só as teclas do modo guest.
    @SuppressLint("RestrictedApi")
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val control = GamepadInput.controlFor(event.keyCode)
        if (control != null &&
            viewModel.settings.value.gamepadEnabled &&
            routeToGuest()
        ) {
            viewModel.sendGamepadInput(control, event.action == KeyEvent.ACTION_DOWN)
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    /** Envia um D-pad sintético ao framework (foco/clique do Compose). */
    private fun dispatchSyntheticDpad(action: Int, keyCode: Int): Boolean =
        dispatchKeyEvent(KeyEvent(action, keyCode))

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (!viewModel.settings.value.gamepadEnabled) return super.onKeyDown(keyCode, event)
        if (!routeToGuest()) {
            return when (keyCode) {
                // B volta: dispara o back dispatcher (BackHandler dos
                // diálogos/drawer/telas) em vez de ir para o guest.
                KeyEvent.KEYCODE_BUTTON_B -> {
                    if (event.repeatCount == 0) onBackPressedDispatcher.onBackPressed()
                    true
                }
                // A confirma: o Compose clica o item focado com
                // DPAD_CENTER/ENTER — traduz para não depender de o
                // framework tratar BUTTON_A como confirmação.
                KeyEvent.KEYCODE_BUTTON_A ->
                    dispatchSyntheticDpad(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_CENTER)
                else -> super.onKeyDown(keyCode, event)
            }
        }
        val control = GamepadInput.controlFor(event.keyCode) ?: return super.onKeyDown(keyCode, event)
        viewModel.sendGamepadInput(control, true)
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (!viewModel.settings.value.gamepadEnabled) return super.onKeyUp(keyCode, event)
        if (!routeToGuest()) {
            return when (keyCode) {
                KeyEvent.KEYCODE_BUTTON_B -> true
                KeyEvent.KEYCODE_BUTTON_A ->
                    dispatchSyntheticDpad(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_CENTER)
                else -> super.onKeyUp(keyCode, event)
            }
        }
        val control = GamepadInput.controlFor(event.keyCode) ?: return super.onKeyUp(keyCode, event)
        viewModel.sendGamepadInput(control, false)
        return true
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!viewModel.settings.value.gamepadEnabled) return super.onGenericMotionEvent(event)
        if (event.source and InputDevice.SOURCE_JOYSTICK != InputDevice.SOURCE_JOYSTICK) {
            return super.onGenericMotionEvent(event)
        }
        if (!routeToGuest()) {
            // Na UI, o D-pad por eixo hat (alguns controles não mandam
            // KEYCODE_DPAD_*) vira D-pad sintético para mover o foco.
            // Só na borda (entrar/sair de uma direção), para não repetir
            // o movimento a cada evento de movimento do analógico.
            return dispatchHatAsDpad(event) || super.onGenericMotionEvent(event)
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

    // Última direção do hat enviada à UI (-1/0/1 por eixo); só reenvia
    // quando muda, para o foco não andar sozinho com o hat segurado.
    private var lastHatX = 0
    private var lastHatY = 0

    /**
     * Traduz o D-pad por eixo hat em teclas D-pad sintéticas (só nas
     * bordas: entrar numa direção = DOWN, sair = UP). Devolve `true`
     * quando despachou alguma tecla.
     */
    private fun dispatchHatAsDpad(event: MotionEvent): Boolean {
        val hatX = when {
            event.getAxisValue(MotionEvent.AXIS_HAT_X) < -0.5f -> -1
            event.getAxisValue(MotionEvent.AXIS_HAT_X) > 0.5f -> 1
            else -> 0
        }
        val hatY = when {
            event.getAxisValue(MotionEvent.AXIS_HAT_Y) < -0.5f -> -1
            event.getAxisValue(MotionEvent.AXIS_HAT_Y) > 0.5f -> 1
            else -> 0
        }
        var dispatched = false
        if (hatX != lastHatX) {
            if (lastHatX == -1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_LEFT) || dispatched
            if (lastHatX == 1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_RIGHT) || dispatched
            if (hatX == -1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_LEFT) || dispatched
            if (hatX == 1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_RIGHT) || dispatched
            lastHatX = hatX
        }
        if (hatY != lastHatY) {
            if (lastHatY == -1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_UP) || dispatched
            if (lastHatY == 1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_DOWN) || dispatched
            if (hatY == -1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_UP) || dispatched
            if (hatY == 1) dispatched = dispatchSyntheticDpad(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_DOWN) || dispatched
            lastHatY = hatY
        }
        return dispatched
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
}
