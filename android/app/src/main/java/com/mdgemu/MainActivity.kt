package com.mdgemu

import android.annotation.SuppressLint
import android.content.pm.ActivityInfo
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
        if (isFinishing) {
            viewModel.exitGame()
        }
        super.onDestroy()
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
}
