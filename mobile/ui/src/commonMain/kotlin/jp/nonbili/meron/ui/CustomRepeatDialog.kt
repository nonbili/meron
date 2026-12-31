package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.Button
import androidx.compose.material3.DatePicker
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberDatePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp

private val UNIT_KEYS =
    listOf(
        RepeatFreq.Daily to "calendar.repeat.unitDays",
        RepeatFreq.Weekly to "calendar.repeat.unitWeeks",
        RepeatFreq.Monthly to "calendar.repeat.unitMonths",
        RepeatFreq.Yearly to "calendar.repeat.unitYears",
    )

private enum class EndKind { Never, Until, Count }

/**
 * Every N days, weeks, months or years: on which weekdays, on which day of the
 * month, and until when. Done hands back the rule as the core keeps it (a
 * plain choice when it says no more), and the first day it falls on: [first],
 * the series' own, or the next that the rule has. Mirrors desktop's
 * CustomRepeatDialog.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun CustomRepeatDialog(
    value: String,
    first: CivilDate,
    onDone: (String, CivilDate) -> Unit,
    onDismiss: () -> Unit,
) {
    val startWeekday = ruleWeekday(first)
    // The week the picker shows, Monday 0: an every-other-week rule made here
    // skips the weeks as they are shown. A rule that already has days keeps
    // its own week start.
    val weekStart = (firstDayOfWeek() + 6) % 7
    var rule by remember {
        val own = parseRepeat(value)
        var rule = initialRule(value, first)
        if (own?.weekdays.isNullOrEmpty()) rule = rule.copy(weekStart = weekStart)
        // The series' first day is always one of a weekly rule's: RFC 5545
        // leaves a start the rule does not match to each client to read its
        // own way.
        if (rule.freq == RepeatFreq.Weekly && startWeekday !in rule.weekdays) rule = rule.copy(weekdays = (rule.weekdays + startWeekday).sorted())
        mutableStateOf(rule)
    }
    // What the number fields hold while being typed, which may be empty.
    var intervalText by remember { mutableStateOf(rule.interval.toString()) }
    var countText by remember { mutableStateOf((rule.end as? RepeatEnd.Count)?.count?.toString() ?: "10") }
    var until by remember { mutableStateOf((rule.end as? RepeatEnd.Until)?.date ?: first) }
    var endKind by remember {
        mutableStateOf(
            when (rule.end) {
                is RepeatEnd.Count -> EndKind.Count
                is RepeatEnd.Until -> EndKind.Until
                RepeatEnd.Never -> EndKind.Never
            },
        )
    }
    var unitMenu by remember { mutableStateOf(false) }
    var pickingUntil by remember { mutableStateOf(false) }

    val long = weekdayNames(DateStyle.WeekdayLong)
    val narrow = weekdayNames(DateStyle.WeekdayNarrow)
    val order = (0 until 7).map { (weekStart + it) % 7 }
    // The day the series starts on for the rule to have it, if any month does.
    val start = remember(rule.freq, rule.place, rule.month, first) { firstDate(rule, first) }

    val interval = intervalText.toIntOrNull()
    val count = countText.toIntOrNull()
    val intervalValid = interval != null && interval in 1..MAX_REPEAT_INTERVAL
    val end =
        when (endKind) {
            EndKind.Never -> RepeatEnd.Never
            EndKind.Count -> RepeatEnd.Count(count ?: 0)
            EndKind.Until -> RepeatEnd.Until(until)
        }
    val endValid =
        when (end) {
            RepeatEnd.Never -> true
            is RepeatEnd.Count -> end.count in 1..MAX_REPEAT_COUNT
            is RepeatEnd.Until -> end.date >= (start ?: first)
        }
    val valid = start != null && intervalValid && endValid && (rule.freq != RepeatFreq.Weekly || rule.weekdays.isNotEmpty())
    // While a field is being typed into, the summary shows what is valid of it.
    val result = rule.copy(interval = if (intervalValid) interval!! else 1, end = if (endValid) end else RepeatEnd.Never)

    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("calendar.repeat.customTitle")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(tr("calendar.repeat.repeatEvery"), style = MaterialTheme.typography.labelMedium)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = intervalText,
                            onValueChange = { intervalText = it.filter(Char::isDigit).take(3) },
                            singleLine = true,
                            isError = !intervalValid,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.width(80.dp),
                        )
                        Box {
                            TextButton(onClick = { unitMenu = true }) {
                                Text(tr(UNIT_KEYS.first { it.first == rule.freq }.second, mapOf("count" to (if (intervalValid) interval else 1))))
                            }
                            MeronDropdownMenu(expanded = unitMenu, onDismissRequest = { unitMenu = false }) {
                                UNIT_KEYS.forEach { (freq, key) ->
                                    DropdownMenuItem(
                                        text = { Text(tr(key, mapOf("count" to (if (intervalValid) interval else 1)))) },
                                        onClick = {
                                            unitMenu = false
                                            if (freq != rule.freq) rule = withFreq(rule, freq, first)
                                        },
                                    )
                                }
                            }
                        }
                    }
                }

                if (rule.freq == RepeatFreq.Weekly) {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(tr("calendar.repeat.repeatOn"), style = MaterialTheme.typography.labelMedium)
                        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            order.forEach { day ->
                                val on = day in rule.weekdays
                                // The series' first day cannot be taken out.
                                val locked = day == startWeekday
                                Box(
                                    Modifier
                                        .size(34.dp)
                                        .clip(CircleShape)
                                        .background(if (on) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHigh)
                                        .clickable(enabled = !locked) {
                                            rule = rule.copy(weekdays = if (on) rule.weekdays - day else (rule.weekdays + day).sorted())
                                        }.semantics {
                                            contentDescription = long[day]
                                            selected = on
                                        },
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        narrow[day],
                                        fontWeight = FontWeight.SemiBold,
                                        color = if (on) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    }
                }

                if (rule.freq == RepeatFreq.Monthly || rule.freq == RepeatFreq.Yearly) {
                    RepeatPlaceFields(rule, first, order) { place, month -> rule = rule.copy(place = place, month = month) }
                }

                Column {
                    Text(tr("calendar.fields.ends"), style = MaterialTheme.typography.labelMedium)
                    EndRow(endKind == EndKind.Never, tr("calendar.repeat.endNever"), onSelect = { endKind = EndKind.Never })
                    EndRow(endKind == EndKind.Until, tr("calendar.repeat.endOn"), onSelect = { endKind = EndKind.Until }) {
                        TextButton(enabled = endKind == EndKind.Until, onClick = { pickingUntil = true }) {
                            Text(formatDate(localMidnight(until) * 1000, DateStyle.MonthDayYear), color = if (endKind == EndKind.Until && !endValid) MaterialTheme.colorScheme.error else androidx.compose.ui.graphics.Color.Unspecified)
                        }
                    }
                    EndRow(endKind == EndKind.Count, tr("calendar.repeat.endAfter"), onSelect = { endKind = EndKind.Count }) {
                        OutlinedTextField(
                            value = countText,
                            onValueChange = { countText = it.filter(Char::isDigit).take(3) },
                            enabled = endKind == EndKind.Count,
                            isError = endKind == EndKind.Count && !endValid,
                            singleLine = true,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                            modifier = Modifier.width(80.dp),
                        )
                        Text(
                            tr("calendar.repeat.occurrences", mapOf("count" to (count ?: 1))),
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier.padding(start = 8.dp),
                        )
                    }
                }

                if (start != null) {
                    RepeatPreview(result, start)
                    if (start != first) {
                        Text(
                            tr("calendar.repeat.startsOn", mapOf("date" to formatDate(localMidnight(start) * 1000, DateStyle.WeekdayDate))),
                            style = MaterialTheme.typography.bodySmall,
                            fontWeight = FontWeight.Medium,
                        )
                    }
                }
            }
        },
        confirmButton = { Button(enabled = valid, onClick = { onDone(formatRepeat(result), start ?: first) }) { Text(tr("buttons.done")) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )

    if (pickingUntil) {
        val picker = rememberDatePickerState(initialSelectedDateMillis = until.utcSeconds * 1000)
        MeronDatePickerDialog(
            onDismissRequest = { pickingUntil = false },
            confirmButton = {
                TextButton(onClick = {
                    picker.selectedDateMillis?.let { until = CivilDate.ofUtcSeconds(it / 1000) }
                    pickingUntil = false
                }) { Text(tr("buttons.save")) }
            },
            dismissButton = { TextButton(onClick = { pickingUntil = false }) { Text(tr("buttons.cancel")) } },
        ) { DatePicker(state = picker) }
    }
}

private enum class PlaceMode(
    val key: String,
) {
    Day("calendar.repeat.dayOfMonth"),
    Weekdays("calendar.repeat.weekdayOfMonth"),
    FirstBusiness("calendar.repeat.firstBusinessDay"),
    LastBusiness("calendar.repeat.lastBusinessDay"),
}

/** Several nth weekdays are enough for any schedule said in words. */
private const val MAX_WEEKDAYS = 6

/** Where in the month a monthly or yearly rule falls, and a yearly one's
 *  month: free of the event's own [first] day, which moves to the first date
 *  chosen here. [order] is the weekdays as this locale's week has them. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RepeatPlaceFields(
    rule: RepeatRule,
    first: CivilDate,
    order: List<Int>,
    onChange: (RepeatPlace, Int?) -> Unit,
) {
    val shown = spelledOut(rule, first)
    val place = shown.place ?: return
    val month = shown.month.takeIf { rule.freq == RepeatFreq.Yearly }
    val names = weekdayNames(DateStyle.WeekdayLong)

    // 2028 is a leap year, so 29 February is offered.
    fun daysIn(month: Int?) = if (month == null) 31 else daysInMonth(2028, month)
    val mode =
        when (place) {
            is RepeatPlace.Day -> PlaceMode.Day
            is RepeatPlace.Weekdays -> PlaceMode.Weekdays
            is RepeatPlace.BusinessDay -> if (place.nth == 1) PlaceMode.FirstBusiness else PlaceMode.LastBusiness
        }
    Column {
        if (month != null) {
            val months = monthNames()
            ChoiceMenu(tr("calendar.month"), month, (1..12).toList(), { months[it - 1] }) { picked ->
                onChange(if (place is RepeatPlace.Day) RepeatPlace.Day(minOf(place.day, daysIn(picked))) else place, picked)
            }
        }
        FlowRow {
            ChoiceMenu(tr("calendar.repeat.repeatOn"), mode, PlaceMode.entries, { tr(it.key) }) { picked ->
                onChange(
                    when (picked) {
                        PlaceMode.Day -> RepeatPlace.Day(minOf(first.day, daysIn(month)))
                        PlaceMode.Weekdays -> RepeatPlace.Weekdays(listOf(NthWeekday(weekdayPlace(first).first, ruleWeekday(first))))
                        PlaceMode.FirstBusiness -> RepeatPlace.BusinessDay(1)
                        PlaceMode.LastBusiness -> RepeatPlace.BusinessDay(-1)
                    },
                    month,
                )
            }
            if (place is RepeatPlace.Day) {
                val lastDay = tr("calendar.repeat.lastDay")
                ChoiceMenu(tr("calendar.repeat.dayOfMonth"), place.day, (1..daysIn(month)) + -1, { if (it == -1) lastDay else it.toString() }) {
                    onChange(RepeatPlace.Day(it), month)
                }
            }
        }
        if (place is RepeatPlace.Weekdays) {
            place.days.forEachIndexed { index, day ->
                fun change(changed: NthWeekday) = onChange(RepeatPlace.Weekdays(place.days.mapIndexed { at, old -> if (at == index) changed else old }), month)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ChoiceMenu(tr("calendar.repeat.repeatOn"), day.nth, NTHS, { tr(nthKey(it)) }) { change(day.copy(nth = it)) }
                    ChoiceMenu(tr("calendar.repeat.weekdayOfMonth"), day.weekday, order, { names[it] }) { change(day.copy(weekday = it)) }
                    if (place.days.size > 1) {
                        val label = tr("calendar.repeat.nthWeekday", mapOf("nth" to tr(nthKey(day.nth)), "weekday" to names[day.weekday]))
                        IconButton(onClick = { onChange(RepeatPlace.Weekdays(place.days.filterIndexed { at, _ -> at != index }), month) }) {
                            Icon(Icons.Filled.Close, contentDescription = "${tr("buttons.delete")}: $label", modifier = Modifier.size(18.dp))
                        }
                    }
                }
            }
            if (place.days.size < MAX_WEEKDAYS) {
                TextButton(onClick = {
                    // The same weekday again, at a place not taken yet.
                    val weekday = place.days.last().weekday
                    val taken = place.days.filter { it.weekday == weekday }.map { it.nth }
                    onChange(RepeatPlace.Weekdays(place.days + NthWeekday(NTHS.firstOrNull { it !in taken } ?: 1, weekday)), month)
                }) {
                    Icon(Icons.Filled.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                    Text(tr("calendar.repeat.addWeekday"), modifier = Modifier.padding(start = 6.dp))
                }
            }
        }
    }
}

/** A choice shown as text, opening the others in a menu. [label] says what it
 *  is for to a screen reader. */
@Composable
private fun <T> ChoiceMenu(
    label: String,
    value: T,
    options: List<T>,
    name: @Composable (T) -> String,
    onPick: (T) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    val shown = name(value)
    Box {
        TextButton(onClick = { open = true }, modifier = Modifier.semantics { contentDescription = "$label: $shown" }) {
            Text(shown)
            Icon(Icons.Filled.ArrowDropDown, contentDescription = null)
        }
        MeronDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEach { option ->
                DropdownMenuItem(
                    text = { Text(name(option)) },
                    onClick = {
                        open = false
                        if (option != value) onPick(option)
                    },
                )
            }
        }
    }
}

private const val PREVIEW_DATES = 4

/** What a repeat comes to: the rule in words, its next dates, and whether some
 *  months or years are left out. [first] is the series' first day. */
@Composable
internal fun RepeatPreview(
    rule: RepeatRule,
    first: CivilDate,
    modifier: Modifier = Modifier,
) {
    val locale = LocalAppLocale.current
    val dates =
        remember(rule, first) {
            val today = localDateParts(currentTimeMillis()).let { CivilDate(it.year, it.month, it.day) }
            upcomingDates(rule, first, PREVIEW_DATES, maxOf(today, first))
        }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        val style = MaterialTheme.typography.bodySmall
        val color = MaterialTheme.colorScheme.onSurfaceVariant
        Text(describeRepeat(spelledOut(rule, first)) { key, args -> localizedString(locale, key, args) }, style = style, color = color)
        if (dates.isNotEmpty()) {
            val shown = dates.joinToString(" · ") { formatDate(localMidnight(it) * 1000, DateStyle.MonthDayYear) }
            Text(tr("calendar.repeat.upcoming", mapOf("dates" to shown)), style = style, color = color)
        }
        if (skipsDates(rule, first)) Text(tr("calendar.repeat.skipsDates"), style = style, color = color)
    }
}

@Composable
private fun EndRow(
    selected: Boolean,
    label: String,
    onSelect: () -> Unit,
    trailing: @Composable () -> Unit = {},
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clickable(onClick = onSelect),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = onSelect)
        Text(label, modifier = Modifier.width(64.dp))
        trailing()
    }
}
