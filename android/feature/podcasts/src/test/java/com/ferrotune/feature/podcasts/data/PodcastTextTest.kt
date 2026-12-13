package com.ferrotune.feature.podcasts.data

import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PodcastTextTest {
    @Test
    fun htmlToTextKeepsTextAndDropsMarkup() {
        val html = "<p>Hosts: <a href=\"https://example.test\">Ada</a> &amp; Ben</p><p>Guest&nbsp;Cy</p>"

        assertEquals("Hosts: Ada & Ben\nGuest Cy", htmlToText(html))
    }

    @Test
    fun htmlToTextDropsScriptsAndStyles() {
        val html = "<style>p { color: red }</style>Notes<script>alert('x')</script>"

        assertEquals("Notes", htmlToText(html))
    }

    @Test
    fun htmlToTextDecodesEntitiesOnlyOnce() {
        assertEquals("&lt;b&gt; AB", htmlToText("&amp;lt;b&amp;gt; &#65;&#x42;"))
    }

    @Test
    fun htmlToTextLeavesMarkupLikeTextAsItIsWhenItIsNotAnEntity() {
        assertEquals("Tom &amp Jerry", htmlToText("Tom &amp Jerry"))
    }

    @Test
    fun publishedDateIsTheUtcDayInTheLocaleStyle() {
        val formatted = formatPublishedDate("2026-12-01T23:30:00Z", Locale.US)!!

        assertTrue(formatted, formatted.contains("2026") && formatted.contains("Dec"))
    }

    @Test
    fun publishedDateIsMissingWithoutADate() {
        assertNull(formatPublishedDate(null))
        assertNull(formatPublishedDate("soon"))
    }
}
