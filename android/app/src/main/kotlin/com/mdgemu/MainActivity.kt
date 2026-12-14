package com.mdgemu

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.pm.ActivityInfo
import android.hardware.input.InputManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.HapticFeedbackConstants
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import android.view.WindowInsetsController
import com.mdgemu.data.PhysicalGamepadMapping
import io.flutter.embedding.android.FlutterActivity
import io.flutter.embedding.engine.FlutterEngine
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Activity única do app, agora host do Flutter.
 *
 * - A interface inteira é Flutter (`../../lib/`); esta Activity é a casca:
 *   engine, ponte Pigeon, orientação/imersão e a entrada do gamepad físico
 *   (que precisa capturar KeyEvent/MotionEvent antes do engine, sem round-trip
 *   pelo Dart).
 * - Telas do app: retrato em telefones. Editor de controles: paisagem.
 * - Jogo: paisagem `sensorLandscape`, barras escondidas, tela ligada,
 *   shortEdges no recorte. Ao sair, restaura tudo.
 */
class MainActivity : FlutterActivity(), MdgHostActivity {

    private val host: MdgHost by lazy { MdgHost(applicationContext) }
    private var engineConfigured = false

    // --- Flutter ----------------------------------------------------------

    override fun configureFlutterEngine(flutterEngine: FlutterEngine) {
        super.configureFlutterEngine(flutterEngine)
        if (engineConfigured) return
        engineConfigured = true
        val messenger = flutterEngine.dartExecutor.binaryMessenger
        PigeonApi.MdgHostApi.setUp(messenger, host)
        host.flutterApi = PigeonApi.MdgFlutterApi(messenger)
        host.hostActivity = this
        flutterEngine.platformViewsController.registry
            .registerViewFactory("mdg/game_surface", GameSurfaceFactory(host))
    }

    override fun cleanUpFlutterEngine(flutterEngine: FlutterEngine) {
        host.hostActivity = null
        host.flutterApi = null
        super.cleanUpFlutterEngine(flutterEngine)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        inputManager.registerInputDeviceListener(deviceListener, null)
    }

    override fun onDestroy() {
        inputManager.unregisterInputDeviceListener(deviceListener)
        if (isFinishing) {
            host.dispose()
        }
        super.onDestroy()
    }

    override fun onPause() {
        if (host.gameSession.state is GameRuntimeState.Running) {
            host.gameSession.pause()
        }
        super.onPause()
    }

    // --- Pickers SAF (startActivityForResult: Activity simples) -----------

    override fun openFolderPicker() {
        startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), REQ_FOLDER)
    }

    override fun openDriverPicker() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "application/zip"
        }
        startActivityForResult(intent, REQ_DRIVER)
    }

    override fun openCoverPicker() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "image/*"
        }
        startActivityForResult(intent, REQ_COVER)
    }

    override fun openProfileImport() {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "application/json"
        }
        startActivityForResult(intent, REQ_PROFILE_IMPORT)
    }

    override fun openProfileExport(profileId: String) {
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = "application/json"
            putExtra(Intent.EXTRA_TITLE, "mdg-perfil-$profileId.json")
        }
        startActivityForResult(intent, REQ_PROFILE_EXPORT)
    }

    override fun openAllFilesAccess() {
        GameFolder.ensureAllFilesAccess(this)
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        val uri = if (resultCode == Activity.RESULT_OK) data?.data else null
        when (requestCode) {
            REQ_FOLDER -> host.onFolderPicked(uri)
            REQ_DRIVER -> host.onDriverZipPicked(uri)
            REQ_COVER -> host.onConvertCoverPicked(uri)
            REQ_PROFILE_IMPORT -> {
                val json = if (uri == null) null else runCatching {
                    contentResolver.openInputStream(uri!!)?.use { stream ->
                        stream.readBytes().decodeToString()
                    }
                }.getOrNull()
                if (json == null) {
                    host.notifyProfileImportFailed()
                } else {
                    host.importProfileFrom(json)
                }
            }
            REQ_PROFILE_EXPORT -> {
                val ok = uri != null && runCatching {
                    val profile = host.pendingExportProfile()
                    if (profile != null && uri != null) {
                        val json = com.mdgemu.data.encodeControlProfile(profile)
                        contentResolver.openOutputStream(uri!!)?.use { stream ->
                            stream.write(json.toByteArray(Charsets.UTF_8))
                        } != null
                    } else {
                        false
                    }
                }.getOrDefault(false)
                host.onProfileExportResult(ok)
            }
        }
    }

    override fun onResume() {
        super.onResume()
        host.pushAllFilesAccess(GameFolder.hasAllFilesAccess(this))
    }

    // --- MdgHostActivity ---------------------------------------------------

    override fun applyGameMode(active: Boolean) {
        gameModeActive = active
        applyOrientation()
        val window = window
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val controller = window.insetsController
            if (controller != null) {
                if (active) {
                    controller.systemBarsBehavior =
                        WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                    controller.hide(WindowInsetsCompat.Type.systemBars())
                } else {
                    controller.show(WindowInsetsCompat.Type.systemBars())
                }
            }
        } else {
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = if (active) {
                android.view.View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY or
                    android.view.View.SYSTEM_UI_FLAG_FULLSCREEN or
                    android.view.View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or
                    android.view.View.SYSTEM_UI_FLAG_LAYOUT_STABLE
            } else {
                android.view.View.SYSTEM_UI_FLAG_LAYOUT_STABLE
            }
        }
        if (active) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        } else {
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

    override fun applyEditorMode(active: Boolean) {
        editorModeActive = active
        applyOrientation()
    }

    override fun hapticTick() {
        window.decorView.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
    }

    private var gameModeActive = false
    private var editorModeActive = false

    @SuppressLint("SourceLockedOrientationActivity")
    private fun applyOrientation() {
        requestedOrientation = if (gameModeActive || editorModeActive) {
            ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        } else {
            ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        }
    }

    // --- Gamepad físico -----------------------------------------------------
    //
    // Dois modos, sem misturar: jogo rodando e UI sem capturar → guest;
    // qualquer outro caso → o pad opera a UI (foco/voltar do Flutter via
    // KeyEvent sintético; o Dart trata KEYCODE_BUTTON_A/B também).

    private val inputManager by lazy { getSystemService(InputManager::class.java) }

    private val deviceListener = object : InputManager.InputDeviceListener {
        override fun onInputDeviceAdded(deviceId: Int) = host.refreshGamepads()
        override fun onInputDeviceRemoved(deviceId: Int) = host.refreshGamepads()
        override fun onInputDeviceChanged(deviceId: Int) = host.refreshGamepads()
    }


    /** Relata uma tecla do controle à sonda (só com a sonda ligada). */
    private fun reportProbeKey(event: KeyEvent) {
        if (event.action != KeyEvent.ACTION_DOWN || event.repeatCount != 0) return
        if (event.source and (InputDevice.SOURCE_GAMEPAD or InputDevice.SOURCE_JOYSTICK) == 0) return
        host.reportProbe(label = GamepadInput.keyLabel(event.keyCode), detail = null)
    }

    private var lastProbeAxis: Int? = null
    private var lastProbeAxisValue = 0f

    private fun reportProbeMotion(event: MotionEvent) {
        val axis = GamepadInput.dominantAxis(stickAxisValues(event), 0.2f) ?: return
        val value = (event.getAxisValue(axis) * 100f).let { it.roundToInt() / 100f }
        if (axis != lastProbeAxis || abs(value - lastProbeAxisValue) >= 0.1f) {
            lastProbeAxis = axis
            lastProbeAxisValue = value
            host.reportProbe(
                label = GamepadInput.axisLabel(axis),
                detail = String.format(java.util.Locale.US, "%.2f", value),
            )
        }
    }

    private fun stickAxisValues(event: MotionEvent): Map<Int, Float> = mapOf(
        MotionEvent.AXIS_X to event.getAxisValue(MotionEvent.AXIS_X),
        MotionEvent.AXIS_Y to event.getAxisValue(MotionEvent.AXIS_Y),
        MotionEvent.AXIS_Z to event.getAxisValue(MotionEvent.AXIS_Z),
        MotionEvent.AXIS_RZ to event.getAxisValue(MotionEvent.AXIS_RZ),
        MotionEvent.AXIS_HAT_X to event.getAxisValue(MotionEvent.AXIS_HAT_X),
        MotionEvent.AXIS_HAT_Y to event.getAxisValue(MotionEvent.AXIS_HAT_Y),
        MotionEvent.AXIS_LTRIGGER to event.getAxisValue(MotionEvent.AXIS_LTRIGGER),
        MotionEvent.AXIS_RTRIGGER to event.getAxisValue(MotionEvent.AXIS_RTRIGGER),
    )

    private fun capturableAxisValues(event: MotionEvent): Map<Int, Float> = mapOf(
        MotionEvent.AXIS_X to event.getAxisValue(MotionEvent.AXIS_X),
        MotionEvent.AXIS_Y to event.getAxisValue(MotionEvent.AXIS_Y),
        MotionEvent.AXIS_Z to event.getAxisValue(MotionEvent.AXIS_Z),
        MotionEvent.AXIS_RZ to event.getAxisValue(MotionEvent.AXIS_RZ),
        MotionEvent.AXIS_RX to event.getAxisValue(MotionEvent.AXIS_RX),
        MotionEvent.AXIS_RY to event.getAxisValue(MotionEvent.AXIS_RY),
        MotionEvent.AXIS_HAT_X to event.getAxisValue(MotionEvent.AXIS_HAT_X),
        MotionEvent.AXIS_HAT_Y to event.getAxisValue(MotionEvent.AXIS_HAT_Y),
    )

    /** Tecla de gamepad em modo guest é capturada AQUI, antes do engine. */
    @SuppressLint("RestrictedApi")
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0 &&
            host.isCapturingBinding()
        ) {
            host.reportCaptureKeyEvent(
                event.keyCode,
                event.source,
                event.unicodeChar,
            )
            return true
        }
        reportProbeKey(event)
        val control = GamepadInput.controlFor(event.keyCode, host.currentPhysicalMapping())
        if (control != null &&
            host.settingsSnapshot().gamepadEnabled &&
            host.routeToGuest(event.deviceId)
        ) {
            host.sendGamepadInput(control, event.action == KeyEvent.ACTION_DOWN)
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    private fun dispatchSyntheticDpad(action: Int, keyCode: Int): Boolean =
        dispatchKeyEvent(KeyEvent(action, keyCode))

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (!host.settingsSnapshot().gamepadEnabled) return super.onKeyDown(keyCode, event)
        if (!host.routeToGuest(event.deviceId)) {
            return when (keyCode) {
                KeyEvent.KEYCODE_BUTTON_B -> {
                    if (event.repeatCount == 0) onBackPressed()
                    true
                }
                KeyEvent.KEYCODE_BUTTON_A ->
                    dispatchSyntheticDpad(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_CENTER)
                else -> super.onKeyDown(keyCode, event)
            }
        }
        val control = GamepadInput.controlFor(event.keyCode, host.currentPhysicalMapping())
            ?: return super.onKeyDown(keyCode, event)
        host.sendGamepadInput(control, true)
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (!host.settingsSnapshot().gamepadEnabled) return super.onKeyUp(keyCode, event)
        if (!host.routeToGuest(event.deviceId)) {
            return when (keyCode) {
                KeyEvent.KEYCODE_BUTTON_B -> true
                KeyEvent.KEYCODE_BUTTON_A ->
                    dispatchSyntheticDpad(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_CENTER)
                else -> super.onKeyUp(keyCode, event)
            }
        }
        val control = GamepadInput.controlFor(event.keyCode, host.currentPhysicalMapping())
            ?: return super.onKeyUp(keyCode, event)
        host.sendGamepadInput(control, false)
        return true
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!host.settingsSnapshot().gamepadEnabled) return super.onGenericMotionEvent(event)
        if (event.source and InputDevice.SOURCE_JOYSTICK != InputDevice.SOURCE_JOYSTICK) {
            return super.onGenericMotionEvent(event)
        }
        host.axisCaptureTarget()?.let {
            GamepadInput.dominantAxis(capturableAxisValues(event))?.let { axis ->
                host.completeAxisCapture(axis)
            }
            return true
        }
        reportProbeMotion(event)
        if (!host.routeToGuest(event.deviceId)) {
            return dispatchHatAsDpad(event) || super.onGenericMotionEvent(event)
        }
        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)
        host.sendGamepadInput(EmuInput.DPAD_LEFT, hatX < -0.5f)
        host.sendGamepadInput(EmuInput.DPAD_RIGHT, hatX > 0.5f)
        host.sendGamepadInput(EmuInput.DPAD_UP, hatY < -0.5f)
        host.sendGamepadInput(EmuInput.DPAD_DOWN, hatY > 0.5f)
        val l = event.getAxisValue(MotionEvent.AXIS_LTRIGGER)
        val r = event.getAxisValue(MotionEvent.AXIS_RTRIGGER)
        host.sendGamepadInput(EmuInput.SHOULDER_L, l > 0.5f)
        host.sendGamepadInput(EmuInput.SHOULDER_R, r > 0.5f)
        val mapping = host.currentPhysicalMapping()
        val (leftX, leftY) = mapping.stickAxes(EmuInput.STICK_LEFT)
        val (rightX, rightY) = mapping.stickAxes(EmuInput.STICK_RIGHT)
        sendStickAxis(
            EmuInput.STICK_LEFT,
            event.getAxisValue(leftX),
            event.getAxisValue(leftY),
        )
        sendStickAxis(
            EmuInput.STICK_RIGHT,
            event.getAxisValue(rightX),
            event.getAxisValue(rightY),
        )
        return true
    }

    private var lastHatX = 0
    private var lastHatY = 0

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

    private var lastLeftAxis = 0f to 0f
    private var lastRightAxis = 0f to 0f

    private fun sendStickAxis(stick: Int, rawX: Float, rawY: Float) {
        val (x, y) = EmuInput.axisWithDeadZone(rawX, rawY)
        val quantized = EmuInput.quantizeAxis(x) to EmuInput.quantizeAxis(y)
        val last = if (stick == EmuInput.STICK_LEFT) lastLeftAxis else lastRightAxis
        if (quantized != last) {
            if (stick == EmuInput.STICK_LEFT) lastLeftAxis = quantized else lastRightAxis = quantized
            host.sendGamepadAxis(stick, quantized.first, quantized.second)
        }
    }

    private companion object {
        const val REQ_FOLDER = 4001
        const val REQ_DRIVER = 4002
        const val REQ_COVER = 4003
        const val REQ_PROFILE_IMPORT = 4004
        const val REQ_PROFILE_EXPORT = 4005
    }
}
