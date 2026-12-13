package dev.summ.android

import java.text.DateFormat
import java.util.Date

fun fmtBytes(b: ULong): String = fmtBytes(b.toLong())

fun fmtBytes(b: Long): String {
    val units = arrayOf("B", "KiB", "MiB", "GiB", "TiB")
    var v = b.toDouble()
    var i = 0
    while (v >= 1024 && i < units.size - 1) { v /= 1024; i++ }
    return if (i == 0) "$b B" else String.format("%.1f %s", v, units[i])
}

fun fmtDate(ts: Long): String = if (ts <= 0) "—" else DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(ts * 1000))
