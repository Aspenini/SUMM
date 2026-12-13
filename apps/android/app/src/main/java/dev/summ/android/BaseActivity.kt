package dev.summ.android

import android.os.Bundle
import android.view.InputDevice
import android.view.KeyEvent
import androidx.appcompat.app.AppCompatActivity
import androidx.appcompat.app.AppCompatDelegate
import dev.summ.core.ThemeMode

/**
 * Applies the chosen theme and maps gamepad buttons: A selects, B goes back, L1/R1 switch
 * sections, Y searches, X refreshes. D-pad and analog stick focus movement come from the
 * framework's own focus navigation.
 */
open class BaseActivity : AppCompatActivity() {
    protected var themeMode: ThemeMode = ThemeMode.SYSTEM

    override fun onCreate(savedInstanceState: Bundle?) {
        val app = SummApplication.instance
        themeMode = if (app.ready) app.engine.settings().theme else ThemeMode.SYSTEM
        applyTheme(themeMode)
        if (themeMode == ThemeMode.OLED) setTheme(R.style.Theme_Summ_Oled)
        super.onCreate(savedInstanceState)
    }

    override fun onResume() {
        super.onResume()
        val app = SummApplication.instance
        if (app.ready && app.engine.settings().theme != themeMode) recreate()
    }

    open fun onSectionKey(next: Boolean): Boolean = false
    open fun onSearchKey(): Boolean = false
    open fun onRefreshKey(): Boolean = false

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val fromPad = event.source and InputDevice.SOURCE_GAMEPAD == InputDevice.SOURCE_GAMEPAD
        if (fromPad || KeyEvent.isGamepadButton(event.keyCode)) {
            when (event.keyCode) {
                KeyEvent.KEYCODE_BUTTON_A -> {
                    // Re-dispatch as D-pad center so focused views click.
                    return super.dispatchKeyEvent(KeyEvent(event.downTime, event.eventTime, event.action, KeyEvent.KEYCODE_DPAD_CENTER, event.repeatCount))
                }
                KeyEvent.KEYCODE_BUTTON_B -> {
                    if (event.action == KeyEvent.ACTION_UP) onBackPressedDispatcher.onBackPressed()
                    return true
                }
                KeyEvent.KEYCODE_BUTTON_L1, KeyEvent.KEYCODE_BUTTON_R1 -> {
                    if (event.action == KeyEvent.ACTION_UP) onSectionKey(event.keyCode == KeyEvent.KEYCODE_BUTTON_R1)
                    return true
                }
                KeyEvent.KEYCODE_BUTTON_Y -> {
                    if (event.action == KeyEvent.ACTION_UP) onSearchKey()
                    return true
                }
                KeyEvent.KEYCODE_BUTTON_X -> {
                    if (event.action == KeyEvent.ACTION_UP) onRefreshKey()
                    return true
                }
            }
        }
        return super.dispatchKeyEvent(event)
    }

    companion object {
        fun applyTheme(mode: ThemeMode) {
            AppCompatDelegate.setDefaultNightMode(
                when (mode) {
                    ThemeMode.LIGHT -> AppCompatDelegate.MODE_NIGHT_NO
                    ThemeMode.DARK, ThemeMode.OLED -> AppCompatDelegate.MODE_NIGHT_YES
                    ThemeMode.SYSTEM -> AppCompatDelegate.MODE_NIGHT_FOLLOW_SYSTEM
                }
            )
        }
    }
}
