package dev.doppler

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import java.nio.ByteBuffer

/**
 * A widget as Rust draws it: shapes and words, in points from the top left. `src/widgets/picture.rs` writes what this reads.
 */
class Picture(bytes: ByteArray) {
    private val from = ByteBuffer.wrap(bytes)

    /** When it should be drawn again even if nothing new has come, or 0. */
    val again = from.long

    /** What's read out to someone who can't see it. */
    val spoken = text()

    /** What's on the home screen is still the best there is. */
    val isEmpty = !from.hasRemaining()

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    private val letters = TextPaint(Paint.ANTI_ALIAS_FLAG or Paint.SUBPIXEL_TEXT_FLAG or Paint.LINEAR_TEXT_FLAG)

    /** Paints it once. */
    fun paint(canvas: Canvas) {
        while (from.hasRemaining()) {
            when (val mark = from.get().toInt()) {
                1 -> shape(canvas)
                2 -> line(canvas)
                3 -> box(canvas)
                4 -> words(canvas)
                5 -> pixels(canvas)
                else -> error("a mark numbered $mark")
            }
        }
    }

    private fun text(): String {
        val bytes = ByteArray(from.int)
        from.get(bytes)
        return String(bytes, Charsets.UTF_8)
    }

    private fun area() = RectF(from.float, from.float, from.float, from.float)

    private fun run(into: Path) {
        repeat(from.int) { i ->
            val x = from.float
            val y = from.float
            if (i == 0) into.moveTo(x, y) else into.lineTo(x, y)
        }
    }

    private fun shape(canvas: Canvas) {
        paint.style = Paint.Style.FILL
        paint.color = from.int
        canvas.drawPath(Path().also(::run), paint)
    }

    /** All its runs are one path, so that none darkens another it crosses. */
    private fun line(canvas: Canvas) {
        paint.style = Paint.Style.STROKE
        paint.strokeCap = Paint.Cap.ROUND
        paint.strokeJoin = Paint.Join.ROUND
        paint.color = from.int
        paint.strokeWidth = from.float
        val path = Path()
        repeat(from.int) { run(path) }
        canvas.drawPath(path, paint)
    }

    private fun box(canvas: Canvas) {
        paint.style = Paint.Style.FILL
        paint.color = from.int
        val area = area()
        val radius = from.float
        canvas.drawRoundRect(area, radius, radius, paint)
    }

    private fun words(canvas: Canvas) {
        val color = from.int
        val halo = from.int
        val size = from.float
        val x = from.float
        val y = from.float
        val wide = from.float
        val weight = from.int
        val lines = from.int
        val align = from.int
        val text = text()
        letters.textSize = size
        letters.typeface = Typeface.create(Typeface.DEFAULT, weight, false)
        letters.style = Paint.Style.FILL
        letters.color = color
        if (lines > 1) paragraph(canvas, text, x, y, wide, lines) else label(canvas, text, x, y, wide, align, halo)
    }

    private fun paragraph(canvas: Canvas, text: String, x: Float, y: Float, wide: Float, lines: Int) {
        val layout = StaticLayout.Builder.obtain(text, 0, text.length, letters, wide.toInt())
            .setAlignment(Layout.Alignment.ALIGN_NORMAL)
            .setIncludePad(false)
            .setLineSpacing(0f, LINE * letters.textSize / tall(letters.fontMetrics))
            .setMaxLines(lines)
            .setEllipsize(TextUtils.TruncateAt.END)
            .build()
        canvas.save()
        canvas.translate(x, y)
        layout.draw(canvas)
        canvas.restore()
    }

    private fun label(canvas: Canvas, text: String, x: Float, y: Float, wide: Float, align: Int, halo: Int) {
        // Rust can only guess how wide this phone's letters are, so they're cut short a little later than it has room for.
        val shown = TextUtils.ellipsize(text, letters, wide + SPARE, TextUtils.TruncateAt.END).toString()
        val over = wide - letters.measureText(shown)
        val left = when (align) {
            0 -> x
            1 -> x + over / 2
            else -> x + over
        }
        val metrics = letters.fontMetrics
        val foot = y + (LINE * letters.textSize - tall(metrics)) / 2 - metrics.ascent
        if (halo != 0) halo(canvas, shown, left, foot, halo)
        canvas.drawText(shown, left, foot, letters)
    }

    /** Goes under the letters, which are left as they were. */
    private fun halo(canvas: Canvas, shown: String, left: Float, foot: Float, halo: Int) {
        val color = letters.color
        letters.style = Paint.Style.STROKE
        letters.strokeWidth = HALO
        letters.strokeJoin = Paint.Join.ROUND
        letters.color = halo
        canvas.drawText(shown, left, foot, letters)
        letters.style = Paint.Style.FILL
        letters.color = color
    }

    private fun tall(metrics: Paint.FontMetrics) = metrics.descent - metrics.ascent

    private fun pixels(canvas: Canvas) {
        val area = area()
        val across = from.int
        val down = from.int
        val colors = IntArray(across * down)
        from.asIntBuffer().get(colors)
        from.position(from.position() + 4 * colors.size)
        val bitmap = Bitmap.createBitmap(colors, across, down, Bitmap.Config.ARGB_8888)
        paint.color = OPAQUE
        canvas.drawBitmap(bitmap, null, area, paint)
        bitmap.recycle()
    }

    private companion object {
        /** How tall a line is for the size of its letters. */
        const val LINE = 1.2f
        const val SPARE = 2f
        const val HALO = 3f
        const val OPAQUE = -0x1000000
    }
}
