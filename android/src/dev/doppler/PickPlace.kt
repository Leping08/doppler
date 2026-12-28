package dev.doppler

import android.R.style.Theme_DeviceDefault_Dialog_Alert
import android.R.style.Theme_DeviceDefault_Light_Dialog_Alert
import android.app.Activity
import android.app.AlertDialog
import android.appwidget.AppWidgetManager
import android.content.Intent
import android.content.res.Configuration
import android.os.Bundle
import org.json.JSONObject

/** Asks which saved place a widget is for, when it's put on the home screen or its settings are opened there. */
class PickPlace : Activity() {
    private var id = AppWidgetManager.INVALID_APPWIDGET_ID
    private var dialog: AlertDialog? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        id = intent.getIntExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id)
        // Until a place is picked, Android takes a new widget away again.
        answer(RESULT_CANCELED)
        if (Widgets.kindOf(this, id) == null) return finish()
        Widgets.later {
            val saved = Widgets.saved(this)
            val isNew = Widgets.place(this, id) == null
            runOnUiThread {
                when {
                    isFinishing || isDestroyed -> {}
                    saved.isEmpty() -> sayNoPlaces()
                    saved.size == 1 && isNew -> pick(saved[0])
                    else -> ask(saved)
                }
            }
        }
    }

    override fun onDestroy() {
        dialog?.setOnDismissListener(null)
        dialog?.dismiss()
        super.onDestroy()
    }

    private fun answer(result: Int) = setResult(result, Intent().putExtra(AppWidgetManager.EXTRA_APPWIDGET_ID, id))

    private fun ask(saved: List<JSONObject>) = show {
        setTitle(words("widget_which"))
        setItems(saved.map { it.getString("name") }.toTypedArray()) { _, which -> pick(saved[which]) }
        setNegativeButton(android.R.string.cancel, null)
    }

    private fun sayNoPlaces() = show {
        setTitle(words("widget_no_places"))
        setMessage(words("widget_no_places_why"))
        setPositiveButton(words("widget_open")) { _, _ -> startActivity(Intent(this@PickPlace, DopplerActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
        setNegativeButton(android.R.string.cancel, null)
    }

    private fun show(fill: AlertDialog.Builder.() -> Unit) {
        val isDark = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES
        dialog = AlertDialog.Builder(this, if (isDark) Theme_DeviceDefault_Dialog_Alert else Theme_DeviceDefault_Light_Dialog_Alert)
            .apply(fill)
            .setOnDismissListener { finish() }
            .show()
    }

    private fun pick(place: JSONObject) {
        val kind = Widgets.kindOf(this, id) ?: return finish()
        Widgets.setPlace(this, id, place)
        val app = applicationContext
        Widgets.later {
            Widgets.draw(app, kind, isBlank = true)
            Widgets.schedule(app)
            Widgets.renewNow(app, kind.feed)
        }
        answer(RESULT_OK)
        finish()
    }

    private fun words(name: String) = getString(resources.getIdentifier(name, "string", packageName))
}
