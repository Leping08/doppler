package dev.doppler

import android.Manifest.permission.ACCESS_COARSE_LOCATION
import android.Manifest.permission.ACCESS_FINE_LOCATION
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager.PERMISSION_GRANTED
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import java.lang.ref.WeakReference
import kotlin.concurrent.thread

/**
 * Where the phone is, asked of Android only when someone taps for it. `src/platform/android.rs` is its other half.
 *
 * It uses the phone's own location service and not Google's library, which would be one more thing to build with.
 */
object Where {
    const val REQUEST = 4100

    /** The answers, which Rust knows by the same numbers. */
    private const val FOUND = 0
    private const val NOT_ALLOWED = 1
    private const val TURNED_OFF = 2
    private const val NOT_FOUND = 3

    /** One found this recently will do. */
    private const val RECENT_MS = 2 * 60 * 1000L
    private const val PATIENCE_MS = 20_000L

    private val main = Handler(Looper.getMainLooper())
    private var screen = WeakReference<Activity>(null)
    private var waiting: Thread? = null

    private external fun begin(alertIcon: Int)
    private external fun waitForAsk()
    private external fun heard(answer: Int, lat: Double, lon: Double)

    /** Call on the main thread, once the Rust side is loaded. */
    fun open(activity: Activity) {
        screen = WeakReference(activity)
        if (waiting != null) return
        begin(activity.resources.getIdentifier("alert", "drawable", activity.packageName))
        waiting = thread(name = "where", isDaemon = true) {
            while (true) {
                waitForAsk()
                main.post(::ask)
            }
        }
    }

    fun close(activity: Activity) {
        if (screen.get() === activity) screen.clear()
    }

    private fun has(activity: Activity, permission: String) = activity.checkSelfPermission(permission) == PERMISSION_GRANTED

    private fun isAllowed(activity: Activity) = has(activity, ACCESS_COARSE_LOCATION) || has(activity, ACCESS_FINE_LOCATION)

    private fun ask() {
        val activity = screen.get() ?: return heard(NOT_FOUND, 0.0, 0.0)
        // Once someone has said no twice, Android says no again without asking them.
        if (isAllowed(activity)) find(activity) else activity.requestPermissions(arrayOf(ACCESS_COARSE_LOCATION, ACCESS_FINE_LOCATION), REQUEST)
    }

    /** The person has answered Android's question. */
    fun decided() {
        val activity = screen.get() ?: return heard(NOT_FOUND, 0.0, 0.0)
        if (isAllowed(activity)) find(activity) else heard(NOT_ALLOWED, 0.0, 0.0)
    }

    private fun find(activity: Activity) {
        val service = activity.getSystemService(Context.LOCATION_SERVICE) as LocationManager
        val sources = sources(activity, service)
        if (sources.isEmpty()) return heard(TURNED_OFF, 0.0, 0.0)
        try {
            val last = sources.mapNotNull(service::getLastKnownLocation).maxByOrNull { it.elapsedRealtimeNanos }
            if (last != null && ageMs(last) < RECENT_MS) return heard(FOUND, last.latitude, last.longitude)
            listen(service, sources)
        } catch (_: SecurityException) {
            // Taken away in Settings a moment ago.
            heard(NOT_ALLOWED, 0.0, 0.0)
        }
    }

    private fun ageMs(found: Location) = (SystemClock.elapsedRealtimeNanos() - found.elapsedRealtimeNanos) / 1_000_000

    /** What can find the phone now. Android's own mix of them comes alone, since it already uses the others. */
    private fun sources(activity: Activity, service: LocationManager): List<String> {
        val on = service.getProviders(true)
        if (Build.VERSION.SDK_INT >= 31 && LocationManager.FUSED_PROVIDER in on) return listOf(LocationManager.FUSED_PROVIDER)
        val fine = has(activity, ACCESS_FINE_LOCATION)
        return on.filter { it == LocationManager.NETWORK_PROVIDER || it == LocationManager.GPS_PROVIDER && fine }
    }

    /** Takes the first answer from any of them, and gives up after a while. */
    private fun listen(service: LocationManager, sources: List<String>) {
        var done = false
        lateinit var listener: LocationListener
        fun finish(found: Location?) {
            if (done) return
            done = true
            service.removeUpdates(listener)
            if (found == null) heard(NOT_FOUND, 0.0, 0.0) else heard(FOUND, found.latitude, found.longitude)
        }
        listener = object : LocationListener {
            override fun onLocationChanged(location: Location) = finish(location)

            // Android 10 and older crash without these.
            override fun onProviderEnabled(provider: String) = Unit
            override fun onProviderDisabled(provider: String) = Unit

            @Deprecated("Android 10 and older still call it")
            override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) = Unit
        }
        sources.forEach { service.requestLocationUpdates(it, 0L, 0f, listener, Looper.getMainLooper()) }
        main.postDelayed({ finish(null) }, PATIENCE_MS)
    }
}
