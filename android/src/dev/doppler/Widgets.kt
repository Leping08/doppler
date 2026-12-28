package dev.doppler

import android.app.AlarmManager
import android.app.PendingIntent
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Path
import android.net.Uri
import android.os.Bundle
import android.util.Log
import android.view.View
import android.widget.RemoteViews
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors
import kotlin.concurrent.thread
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt

private const val DAY_MS = 24 * 60 * 60 * 1000L
private const val HOUR_MS = 60 * 60 * 1000L
private const val MINUTE_MS = 60 * 1000L

/** What's fetched together, how often, and the numbers Android knows its two jobs by. */
enum class Feed(val everyMs: Long, val withinMs: Long, val job: Int, val jobNow: Int) {
    FORECAST(HOUR_MS, 20 * MINUTE_MS, 4201, 4203),
    /** Android allows nothing more often than every fifteen minutes. */
    RADAR(15 * MINUTE_MS, 5 * MINUTE_MS, 4202, 4204);

    val kinds get() = Kind.entries.filter { it.feed == this }
}

/** The widgets there are. Rust knows each by its name. The size is for a home screen that doesn't say how large it made one. */
enum class Kind(val provider: Class<out WidgetProvider>, val feed: Feed, val wide: Int, val tall: Int) {
    TODAY(TodayWidget::class.java, Feed.FORECAST, 168, 228),
    DAYS(DaysWidget::class.java, Feed.FORECAST, 348, 228),
    CHART(ChartWidget::class.java, Feed.FORECAST, 348, 228),
    RADAR(RadarWidget::class.java, Feed.RADAR, 348, 350),
}

class TodayWidget : WidgetProvider(Kind.TODAY)
class DaysWidget : WidgetProvider(Kind.DAYS)
class ChartWidget : WidgetProvider(Kind.CHART)
class RadarWidget : WidgetProvider(Kind.RADAR)

/** Hears from Android about the widgets of one kind. */
abstract class WidgetProvider(private val kind: Kind) : AppWidgetProvider() {

    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            Widgets.DRAW -> soon { Widgets.draw(context, kind) }
            // Doppler was open a moment ago, where a place may have been renamed or the units changed.
            Widgets.RENEW -> soon {
                Widgets.draw(context, kind)
                Widgets.renewNow(context, kind.feed)
            }
            else -> super.onReceive(context, intent)
        }
    }

    /** After the phone has started or Doppler was updated, when the home screen has nothing to show. */
    override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) = soon { Widgets.begin(context, kind) }

    /** It has another size. */
    override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) = soon { Widgets.draw(context, kind) }

    override fun onDeleted(context: Context, ids: IntArray) = soon {
        Widgets.forget(context, ids)
        Widgets.schedule(context)
    }

    /** Android gives this thread too little time for it. */
    private fun soon(work: () -> Unit) {
        val pending: BroadcastReceiver.PendingResult? = goAsync()
        Widgets.later {
            try {
                work()
            } finally {
                pending?.finish()
            }
        }
    }
}

/** Fetches what the widgets show, when Android finds it a good time and there's a network. */
class Renewer : JobService() {

    override fun onStartJob(job: JobParameters): Boolean {
        val feed = Feed.entries.find { job.jobId == it.job || job.jobId == it.jobNow } ?: return false
        thread(name = "renew") {
            val isDone = renew(feed)
            Widgets.later {
                try {
                    // Without anything new they may still have grown old.
                    feed.kinds.forEach { Widgets.draw(this, it, mayRenew = false) }
                } finally {
                    jobFinished(job, !isDone)
                }
            }
        }
        return true
    }

    /** The network went away, or there was no more time. Android tries again. */
    override fun onStopJob(job: JobParameters) = true

    private fun renew(feed: Feed) = try {
        Widgets.renew(this, feed)
    } catch (error: Throwable) {
        Log.e(Widgets.TAG, "couldn't renew", error)
        false
    }
}

/**
 * The widgets on the home screen. Rust fetches and draws them, in `src/widgets.rs`; this hands them to Android.
 *
 * It all runs in a process of its own, since closing the app's screen ends the app's.
 */
object Widgets {
    const val TAG = "doppler"
    const val DRAW = "dev.doppler.DRAW"
    const val RENEW = "dev.doppler.RENEW"

    /** Android refuses a widget whose pictures take more than one and a half screens. This is each one's share of a screen. */
    private const val SHARE = 0.225f
    private const val ALARM_WINDOW_MS = 10 * MINUTE_MS
    private const val REPLACE = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

    private val worker = Executors.newSingleThreadExecutor()
    private val rust by lazy { System.loadLibrary("doppler") }

    /** Takes a question in JSON, and says nothing if it can't be answered. */
    private external fun ask(question: ByteArray): ByteArray?

    private fun ask(context: Context, question: JSONObject): ByteArray {
        rust
        question.put("files", context.filesDir.path).put("cache", context.cacheDir.path)
        return ask(question.toString().toByteArray()) ?: ByteArray(0)
    }

    /** Does things one after another, off the main thread. */
    fun later(work: () -> Unit) = worker.execute {
        try {
            work()
        } catch (error: Throwable) {
            Log.e(TAG, "a widget failed", error)
        }
    }

    // ---- which place each is for

    private fun places(context: Context) = context.getSharedPreferences("widgets", Context.MODE_PRIVATE)

    fun saved(context: Context): List<JSONObject> {
        val answer = ask(context, JSONObject().put("do", "places"))
        val all = if (answer.isEmpty()) JSONArray() else JSONArray(String(answer, Charsets.UTF_8))
        return List(all.length(), all::getJSONObject)
    }

    fun place(context: Context, id: Int) = places(context).getString(id.toString(), null)?.let(::JSONObject)

    fun setPlace(context: Context, id: Int, place: JSONObject) = places(context).edit().putString(id.toString(), place.toString()).apply()

    fun forget(context: Context, ids: IntArray) {
        val edit = places(context).edit()
        ids.forEach { edit.remove(it.toString()) }
        edit.apply()
    }

    private fun ids(context: Context, kind: Kind): IntArray = AppWidgetManager.getInstance(context).getAppWidgetIds(ComponentName(context, kind.provider))

    fun kindOf(context: Context, id: Int): Kind? {
        val provider = AppWidgetManager.getInstance(context).getAppWidgetInfo(id)?.provider ?: return null
        return Kind.entries.find { ComponentName(context, it.provider) == provider }
    }

    private fun question(kind: Kind, place: JSONObject) = JSONObject().put("kind", kind.name.lowercase()).put("place", place)

    // ---- fetching

    /** For widgets the home screen has nothing of yet. */
    fun begin(context: Context, kind: Kind) {
        draw(context, kind, isBlank = true)
        schedule(context)
        renewNow(context, kind.feed)
    }

    /** It says whether all of it went well. */
    fun renew(context: Context, feed: Feed): Boolean {
        val all = feed.kinds.flatMap { kind -> ids(context, kind).toList().mapNotNull { place(context, it) }.map { question(kind, it) } }
        if (all.isEmpty()) return true
        return ask(context, JSONObject().put("do", "renew").put("widgets", JSONArray(all))).firstOrNull()?.toInt() == 1
    }

    /** Has Android renew them now and then, or no longer once none is left. */
    fun schedule(context: Context) {
        val jobs = context.getSystemService(JobScheduler::class.java)
        for (feed in Feed.entries) {
            if (!isWanted(context, feed)) {
                jobs.cancel(feed.job)
                jobs.cancel(feed.jobNow)
            } else if (jobs.getPendingJob(feed.job)?.intervalMillis != feed.everyMs) {
                // Asked for again, it would start counting from the beginning.
                jobs.schedule(job(context, feed.job).setPeriodic(feed.everyMs, feed.withinMs).build())
            }
        }
    }

    /** As soon as there's a network. What's still new isn't fetched again. */
    fun renewNow(context: Context, feed: Feed) {
        if (!isWanted(context, feed)) return
        context.getSystemService(JobScheduler::class.java).schedule(job(context, feed.jobNow).build())
    }

    private fun isWanted(context: Context, feed: Feed) = feed.kinds.any { isPlaced(context, it) }

    private fun isPlaced(context: Context, kind: Kind) = ids(context, kind).isNotEmpty()

    private fun job(context: Context, id: Int) = JobInfo.Builder(id, ComponentName(context, Renewer::class.java)).setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)

    /** The app has left the screen. It runs in the app's own process, where nothing else here may. */
    fun appLeft(context: Context) {
        for (kind in Kind.entries) {
            if (isPlaced(context, kind)) context.sendBroadcast(Intent(RENEW).setClass(context, kind.provider))
        }
    }

    // ---- drawing

    /**
     * Draws all of a kind. `isBlank` is whether the home screen has nothing of them from before, and `mayRenew` whether to fetch
     * what's gone: right after fetching it would only go round and round.
     */
    fun draw(context: Context, kind: Kind, isBlank: Boolean = false, mayRenew: Boolean = true) {
        val manager = AppWidgetManager.getInstance(context)
        val again = ids(context, kind).toList().mapNotNull { id ->
            try {
                draw(context, manager, kind, id, isBlank, mayRenew)
            } catch (error: Exception) {
                Log.e(TAG, "couldn't draw a widget", error)
                null
            }
        }
        wake(context, kind, again.minOrNull())
    }

    /** It says when to draw it again. */
    private fun draw(context: Context, manager: AppWidgetManager, kind: Kind, id: Int, isBlank: Boolean, mayRenew: Boolean): Long? {
        val place = place(context, id)
        if (place == null) {
            manager.updateAppWidget(id, unplaced(context, id))
            return null
        }
        val tap = tap(context, kind, id, place)
        val drawn = sizes(manager.getAppWidgetOptions(id), kind).map { size ->
            val (dark, spoken, again) = picture(context, kind, place, size, isDark = true, isBlank) ?: return missing(context, kind, place, size, mayRenew)
            val (light) = picture(context, kind, place, size, isDark = false, isBlank) ?: return null
            val views = views(context)
            views.setImageViewBitmap(res(context, "id", "dark"), dark)
            views.setImageViewBitmap(res(context, "id", "light"), light)
            views.setViewVisibility(res(context, "id", "words"), View.GONE)
            views.setContentDescription(android.R.id.background, spoken)
            views.setOnClickPendingIntent(android.R.id.background, tap)
            views to again
        }
        // Android takes the one held sideways first.
        manager.updateAppWidget(id, if (drawn.size == 2) RemoteViews(drawn[1].first, drawn[0].first) else drawn[0].first)
        return drawn[0].second
    }

    /** With the phone upright and then held sideways, or just the one if they're the same. */
    private fun sizes(options: Bundle, kind: Kind): List<Pair<Int, Int>> {
        fun side(name: String, usual: Int) = options.getInt(name).takeIf { it > 0 } ?: usual
        val upright = side(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH, kind.wide) to side(AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT, kind.tall)
        val sideways = side(AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH, kind.wide) to side(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT, kind.tall)
        return listOf(upright, sideways).distinct()
    }

    /** What the radar was drawn from is gone, and the picture on the home screen stays until there's more. */
    private fun missing(context: Context, kind: Kind, place: JSONObject, size: Pair<Int, Int>, mayRenew: Boolean): Long? {
        if (mayRenew) renewNow(context, kind.feed)
        return look(context, kind, place, size, isDark = true, density = 1f, isBlank = false)?.again?.takeIf { it > 0 }
    }

    private data class Painted(val bitmap: Bitmap, val spoken: String, val again: Long?)

    /** Null if there's nothing better than what's on the home screen. */
    private fun picture(context: Context, kind: Kind, place: JSONObject, size: Pair<Int, Int>, isDark: Boolean, isBlank: Boolean): Painted? {
        val screen = context.resources.displayMetrics
        val (wide, tall) = size
        val density = min(screen.density, sqrt(SHARE * screen.widthPixels * screen.heightPixels / (wide * tall)))
        val picture = look(context, kind, place, size, isDark, density, isBlank)?.takeIf { !it.isEmpty } ?: return null
        val bitmap = Bitmap.createBitmap((wide * density).roundToInt(), (tall * density).roundToInt(), Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.scale(density, density)
        val corner = context.resources.getDimension(res(context, "dimen", "widget_corner")) / screen.density
        canvas.clipPath(Path().apply { addRoundRect(0f, 0f, wide.toFloat(), tall.toFloat(), corner, corner, Path.Direction.CW) })
        picture.paint(canvas)
        return Painted(bitmap, picture.spoken, picture.again.takeIf { it > 0 })
    }

    private fun look(context: Context, kind: Kind, place: JSONObject, size: Pair<Int, Int>, isDark: Boolean, density: Float, isBlank: Boolean): Picture? {
        val question = JSONObject()
            .put("do", "draw")
            .put("widget", question(kind, place))
            .put("size", JSONArray(listOf(size.first, size.second)))
            .put("words", context.resources.configuration.fontScale.toDouble())
            .put("dark", isDark)
            .put("density", density.toDouble())
            .put("is_blank", isBlank)
        return ask(context, question).takeIf { it.isNotEmpty() }?.let(::Picture)
    }

    /** One that no place was picked for. */
    private fun unplaced(context: Context, id: Int): RemoteViews {
        val pick = Intent(AppWidgetManager.ACTION_APPWIDGET_CONFIGURE).setClass(context, PickPlace::class.java).putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
        val views = views(context)
        views.setTextViewText(res(context, "id", "words"), context.getString(res(context, "string", "widget_pick")))
        views.setOnClickPendingIntent(android.R.id.background, PendingIntent.getActivity(context, id, pick, REPLACE))
        return views
    }

    /** Opens Doppler at the place. `src/widgets.rs` reads the link. */
    private fun tap(context: Context, kind: Kind, id: Int, place: JSONObject): PendingIntent {
        val what = if (kind == Kind.RADAR) "radar" else "week"
        val link = Uri.parse("doppler:$what?${place.getDouble("lat")},${place.getDouble("lon")}")
        val open = Intent(Intent.ACTION_VIEW, link).setClass(context, DopplerActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        return PendingIntent.getActivity(context, id, open, REPLACE)
    }

    /** Has them drawn again at some time, for when nothing new comes: they grow old. It doesn't wake a sleeping phone. */
    private fun wake(context: Context, kind: Kind, at: Long?) {
        val alarms = context.getSystemService(AlarmManager::class.java)
        val draw = PendingIntent.getBroadcast(context, 0, Intent(DRAW).setClass(context, kind.provider), REPLACE)
        if (at == null) return alarms.cancel(draw)
        val now = System.currentTimeMillis()
        alarms.setWindow(AlarmManager.RTC, at.coerceIn(now + MINUTE_MS, now + DAY_MS), ALARM_WINDOW_MS, draw)
    }

    private fun views(context: Context) = RemoteViews(context.packageName, res(context, "layout", "widget"))

    /** What's built has no list of its resources' numbers, so they're found by name. */
    private fun res(context: Context, type: String, name: String) = context.resources.getIdentifier(name, type, context.packageName)
}
