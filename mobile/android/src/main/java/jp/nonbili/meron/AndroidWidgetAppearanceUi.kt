package jp.nonbili.meron

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/** The look settings every widget's configure screen shares: where its
 *  colors come from, its text size and its background opacity. */
@Composable
internal fun WidgetAppearanceOptions(
    colors: WidgetColors,
    onColors: (WidgetColors) -> Unit,
    textScale: Int,
    onTextScale: (Int) -> Unit,
    opacity: Int,
    onOpacity: (Int) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.common_theme), style = MaterialTheme.typography.titleSmall)
        Column {
            WidgetColors.available.forEach { choice ->
                val label =
                    when (choice) {
                        WidgetColors.System -> stringResource(R.string.theme_match_system)

                        WidgetColors.Light -> stringResource(R.string.theme_light)

                        WidgetColors.Dark -> stringResource(R.string.theme_dark)

                        WidgetColors.App -> stringResource(R.string.mobile_android_widget_colors_app)

                        // The app's own name for its wallpaper themes, untranslated there too.
                        WidgetColors.Wallpaper -> "Material You"
                    }
                WidgetRadioOption(label, colors == choice) { onColors(choice) }
            }
        }

        WidgetSlider(
            label = stringResource(R.string.settings_appearance_text_size),
            value = textScale,
            valueLabel = "$textScale%",
            range = WIDGET_TEXT_SCALES,
            step = WIDGET_TEXT_SCALE_STEP,
            onChange = onTextScale,
        )
        WidgetSlider(
            label = stringResource(R.string.mobile_android_widget_opacity),
            value = opacity,
            valueLabel = "$opacity%",
            range = 0..100,
            step = 5,
            onChange = onOpacity,
        )
    }
}

@Composable
internal fun WidgetSlider(
    label: String,
    value: Int,
    valueLabel: String,
    range: IntRange,
    step: Int,
    onChange: (Int) -> Unit,
) {
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, modifier = Modifier.weight(1f))
            Text(valueLabel)
        }
        Slider(
            value = value.toFloat(),
            onValueChange = { onChange(it.roundToInt()) },
            valueRange = range.first.toFloat()..range.last.toFloat(),
            steps = (range.last - range.first) / step - 1,
        )
    }
}

@Composable
internal fun WidgetRadioOption(
    label: String,
    selected: Boolean,
    onSelect: () -> Unit,
) {
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .selectable(selected = selected, role = Role.RadioButton, onClick = onSelect)
                .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null)
        Text(label, modifier = Modifier.padding(start = 12.dp))
    }
}
