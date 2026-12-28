package dev.doppler

import android.os.Bundle
import android.os.Process
import dev.rune.RuneActivity

/** Doppler's only screen. Rune draws it; this adds what only Java can ask of Android. */
class DopplerActivity : RuneActivity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // Rune has loaded the Rust side by now.
        Where.open(this)
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        if (requestCode == Where.REQUEST) {
            Where.decided(answered = grantResults.isNotEmpty())
        } else {
            super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        }
    }

    override fun onStop() {
        super.onStop()
        Widgets.appLeft(this)
    }

    override fun onDestroy() {
        val leaving = !isChangingConfigurations
        Where.close(this)
        super.onDestroy()
        // Rust's threads would go on fetching without a screen, and opening the app again would start them a second time.
        if (leaving) {
            Process.killProcess(Process.myPid())
        }
    }
}
