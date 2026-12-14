package com.mdgemu

import android.content.Context
import android.graphics.PixelFormat
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import io.flutter.plugin.common.StandardMessageCodec
import io.flutter.plugin.platform.PlatformView
import io.flutter.plugin.platform.PlatformViewFactory

/**
 * PlatformView da superfície de jogo: um [SurfaceView] real — o mesmo do app
 * Compose — entregue ao núcleo via `GameSession.attachSurface`.
 *
 * Modo de composição: o Dart usa `initExpensiveAndroidView` (hybrid
 * composition). É o único modo em que o SurfaceView vive na hierarquia real
 * da janela e o furo da superfície de vídeo funciona. O `SurfaceView` não
 * consome toque (`onTouchEvent` false), então os overlays de controle do
 * Flutter recebem o multitoque por cima.
 */
class GameSurfaceFactory(private val host: MdgHost) : PlatformViewFactory(StandardMessageCodec.INSTANCE) {
    override fun create(context: Context, viewId: Int, args: Any?): PlatformView =
        GameSurfacePlatformView(context, host)
}

class GameSurfacePlatformView(context: Context, private val host: MdgHost) : PlatformView {

    val surfaceView: SurfaceView = SurfaceView(context)

    init {
        surfaceView.holder.addCallback(holderCallback)
        surfaceView.setZOrderOnTop(false)
        surfaceView.holder.setFormat(PixelFormat.RGBA_8888)
        // O toque passa reto: a superfície é só vídeo; quem decide é o Flutter.
        surfaceView.isFocusable = false
        surfaceView.isFocusableInTouchMode = false
    }

    private val holderCallback = object : SurfaceHolder.Callback {
        override fun surfaceCreated(holder: SurfaceHolder) {
            val frame = holder.surfaceFrame
            if (frame.width() > 0 && frame.height() > 0) {
                host.gameSession.attachSurface(holder.surface, frame.width(), frame.height())
            }
        }

        override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
            host.gameSession.attachSurface(holder.surface, width, height)
        }

        override fun surfaceDestroyed(holder: SurfaceHolder) {
            host.gameSession.detachSurface()
        }
    }

    override fun getView(): SurfaceView = surfaceView

    /** Soltar a superfície ANTES do Flutter descartar a view. */
    override fun dispose() {
        surfaceView.holder.removeCallback(holderCallback)
        host.gameSession.detachSurface()
    }
}
