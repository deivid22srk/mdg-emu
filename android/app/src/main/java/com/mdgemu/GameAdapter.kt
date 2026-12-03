package com.mdgemu

import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.TextView
import androidx.recyclerview.widget.RecyclerView
import java.util.concurrent.Executors

/**
 * Lista de jogos com capa. A capa vem de `GameEntry.coverUri` quando existe
 * (carregada numa thread de I/O) ou é gerada (gradiente + iniciais).
 *
 * O `tag` do ImageView evita mostrar a capa errada quando o item é reciclado.
 */
class GameAdapter(
    private var items: List<GameEntry>,
    private val onClick: (GameEntry) -> Unit,
) : RecyclerView.Adapter<GameAdapter.Holder>() {

    private val io = Executors.newFixedThreadPool(3)

    fun submit(list: List<GameEntry>) {
        items = list
        notifyDataSetChanged()
    }

    class Holder(view: View) : RecyclerView.ViewHolder(view) {
        val cover: ImageView = view.findViewById(R.id.cover)
        val initials: TextView = view.findViewById(R.id.cover_initials)
        val title: TextView = view.findViewById(R.id.title)
        val subtitle: TextView = view.findViewById(R.id.subtitle)
        val card: View = view.findViewById(R.id.game_card)
    }

    override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
        val v = LayoutInflater.from(parent.context)
            .inflate(R.layout.item_game, parent, false)
        return Holder(v)
    }

    override fun getItemCount(): Int = items.size

    override fun onBindViewHolder(holder: Holder, position: Int) {
        val game = items[position]
        holder.title.text = game.name
        holder.subtitle.text = game.relativeExe.substringBeforeLast('/').ifBlank { "pasta do jogo" }
        holder.card.setOnClickListener { onClick(game) }

        // Placeholder imediato: gradiente + iniciais.
        holder.cover.tag = game.key
        holder.cover.setImageDrawable(null)
        holder.cover.setBackgroundColor(Color.TRANSPARENT)
        holder.cover.background = gradientFor(holder, game)
        holder.initials.visibility = View.VISIBLE
        holder.initials.text = game.initials

        val uri = game.coverUri ?: return
        io.execute {
            val bmp = try {
                holder.itemView.context.contentResolver.openInputStream(uri)?.use {
                    BitmapFactory.decodeStream(it)
                }
            } catch (_: Throwable) {
                null
            }
            if (bmp != null) {
                holder.itemView.post {
                    if (holder.cover.tag == game.key) {
                        holder.cover.setImageBitmap(bmp)
                        holder.cover.background = null
                        holder.initials.visibility = View.GONE
                    }
                }
            }
        }
    }

    /** Gradiente determinístico por título (mesma cor a cada abertura). */
    private fun gradientFor(holder: Holder, game: GameEntry): GradientDrawable {
        val ctx = holder.itemView.context
        val hue = (game.name.hashCode() and 0x7fffffff) % 360
        val top = Color.HSVToColor(floatArrayOf(hue.toFloat(), 0.45f, 0.55f))
        val bottom = Color.HSVToColor(floatArrayOf(((hue + 40) % 360).toFloat(), 0.55f, 0.30f))
        val d = GradientDrawable(GradientDrawable.Orientation.TL_BR, intArrayOf(top, bottom))
        d.cornerRadius = ctx.resources.displayMetrics.density * 12f
        return d
    }
}
