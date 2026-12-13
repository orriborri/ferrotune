package com.ferrotune.feature.podcasts.data

import java.text.DateFormat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

private val SCRIPT_OR_STYLE = Regex("<(script|style)[^>]*>[\\s\\S]*?</\\1>", RegexOption.IGNORE_CASE)
private val LINE_BREAK = Regex("<br\\s*/?>|</(p|div|li)>", RegexOption.IGNORE_CASE)
private val TAG = Regex("<[^>]+>")
private val ENTITY = Regex("&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);")
private val NAMED_ENTITIES = mapOf("amp" to "&", "lt" to "<", "gt" to ">", "quot" to "\"", "apos" to "'", "nbsp" to " ")

/**
 * Show Notes and descriptions are feed HTML: keep the text, drop the markup.
 * The result is plain text and never rendered as HTML.
 */
fun htmlToText(html: String): String {
    val withoutScripts = html.replace(SCRIPT_OR_STYLE, "")
    val withBreaks = withoutScripts.replace(LINE_BREAK, "\n")
    val text = decodeEntities(withBreaks.replace(TAG, ""))
    return text.replace(Regex("\n{3,}"), "\n\n").trim()
}

/** Decodes in one pass, so `&amp;lt;` reads as `&lt;` rather than `<`. */
private fun decodeEntities(text: String): String = ENTITY.replace(text) { match ->
    val body = match.groupValues[1]
    val codePoint = when {
        body.startsWith("#x") -> body.drop(2).toIntOrNull(16)
        body.startsWith("#") -> body.drop(1).toIntOrNull()
        else -> null
    }
    when {
        codePoint != null -> codePoint.takeIf { Character.isValidCodePoint(it) }?.let { String(Character.toChars(it)) }
        else -> NAMED_ENTITIES[body]
    } ?: match.value
}

/**
 * The publication day of an ISO-8601 timestamp (its UTC date) in the medium
 * style of the device locale, like "Dec 1, 2026". minSdk 24 has no java.time.
 * Null when there is no date.
 */
fun formatPublishedDate(iso: String?, locale: Locale = Locale.getDefault()): String? {
    val day = iso?.takeIf { it.length >= 10 }?.substring(0, 10) ?: return null
    val parser = SimpleDateFormat("yyyy-MM-dd", Locale.ROOT).apply {
        isLenient = false
        timeZone = TimeZone.getTimeZone("UTC")
    }
    val date: Date = runCatching { parser.parse(day) }.getOrNull() ?: return null
    return DateFormat.getDateInstance(DateFormat.MEDIUM, locale)
        .apply { timeZone = TimeZone.getTimeZone("UTC") }
        .format(date)
}
