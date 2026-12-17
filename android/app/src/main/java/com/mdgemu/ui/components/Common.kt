package com.mdgemu.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearWavyProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.LoadingIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.MaterialShapes
import androidx.compose.material3.toShape
import com.mdgemu.R
import com.mdgemu.ui.theme.spacing

/** Marca do app: uma forma expressiva que remete a um botão de gamepad. */
@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun AppLogo(modifier: Modifier = Modifier, contentDescription: String? = null) {
    // toShape() é @Composable: tem que ser chamado aqui, no escopo de
    // composição. Um val top-level com ele não compila (foi o que quebrou
    // o build na otimização da UI).
    val shape = MaterialShapes.Clover4Leaf.toShape()
    // Tamanho do logo (96dp — dimensão de componente, não espaçamento).
    Box(
        modifier = modifier
            .size(96.dp)
            .clip(shape)
            .semantics {
                if (contentDescription != null) this.contentDescription = contentDescription
            },
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            modifier = Modifier.size(96.dp),
            color = MaterialTheme.colorScheme.primaryContainer,
            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text(
                    text = "M",
                    style = MaterialTheme.typography.displaySmall,
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        }
    }
}

@Composable
fun SectionCard(
    title: String? = null,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(modifier = modifier.fillMaxWidth()) {
        if (title != null) {
            Text(
                text = title,
                // Título de seção é heading: o TalkBack navega por títulos
                // e a ordem das seções fica explícita sem mudar o visual.
                modifier = Modifier.padding(start = MaterialTheme.spacing.sm, end = MaterialTheme.spacing.sm, bottom = MaterialTheme.spacing.sm).semantics { heading() },
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        if (subtitle != null) {
            Text(
                text = subtitle,
                modifier = Modifier.padding(start = MaterialTheme.spacing.sm, end = MaterialTheme.spacing.sm, bottom = MaterialTheme.spacing.sm),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            tonalElevation = 1.dp,
        ) {
            Column(content = content)
        }
    }
}

@Composable
fun SettingsDivider(modifier: Modifier = Modifier) {
    HorizontalDivider(
        modifier = modifier.padding(start = MaterialTheme.spacing.xl, end = MaterialTheme.spacing.xl),
        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
    )
}

@Composable
fun SwitchRow(
    title: String,
    summary: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    ListItem(
        // A fileira inteira alterna: o alvo passa a ser a fileira (72dp com
        // resumo, acima dos 48dp) e o rótulo vai junto para o TalkBack. Sem
        // o merge, o Switch era anunciado solto ("interruptor, ativado"),
        // sem dizer o que ele liga. O Switch interno fica sem ação própria
        // para não duplicar o foco nem o toque.
        modifier = modifier
            .toggleable(
                value = checked,
                onValueChange = onCheckedChange,
                role = Role.Switch,
                enabled = enabled,
            )
            .semantics(mergeDescendants = true) {},
        leadingContent = null,
        trailingContent = {
            Switch(
                checked = checked,
                onCheckedChange = null,
                enabled = enabled,
            )
        },
        supportingContent = { Text(summary) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        content = { Text(title) },
    )
}

@Composable
fun ValueRow(
    title: String,
    value: String,
    modifier: Modifier = Modifier,
    summary: String? = null,
    leadingContent: (@Composable () -> Unit)? = null,
    onClick: (() -> Unit)? = null,
    trailingIcon: ImageVector? = null,
) {
    val trailing: @Composable () -> Unit = {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            if (value.isNotEmpty()) {
                Text(
                    text = value,
                    modifier = Modifier.widthIn(max = 156.dp), // Limite de leitura da coluna de valor, não espaçamento.
                    style = MaterialTheme.typography.labelLarge,
                    color = if (onClick != null) {
                        MaterialTheme.colorScheme.primary
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    textAlign = TextAlign.End,
                )
            }
            if (trailingIcon != null) {
                Icon(
                    imageVector = trailingIcon,
                    contentDescription = null,
                    modifier = Modifier.size(20.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
    if (onClick != null) {
        ListItem(
            modifier = modifier,
            leadingContent = leadingContent,
            trailingContent = trailing,
            supportingContent = summary?.let { { Text(it) } },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            onClick = onClick,
            content = { Text(title) },
        )
    } else {
        ListItem(
            modifier = modifier,
            leadingContent = leadingContent,
            trailingContent = trailing,
            supportingContent = summary?.let { { Text(it) } },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            content = { Text(title) },
        )
    }
}

@Composable
fun InfoPill(
    text: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    containerColor: Color = MaterialTheme.colorScheme.secondaryContainer,
    contentColor: Color = MaterialTheme.colorScheme.onSecondaryContainer,
) {
    Surface(
        modifier = modifier,
        shape = CircleShape,
        color = containerColor,
        contentColor = contentColor,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = MaterialTheme.spacing.md, vertical = MaterialTheme.spacing.sm),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        ) {
            if (icon != null) {
                Icon(icon, contentDescription = null, modifier = Modifier.size(18.dp)) // Ícone da tabela do Material 3 (small).
            }
            Text(
                text = text,
                style = MaterialTheme.typography.labelMedium,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
fun RestartBadge(modifier: Modifier = Modifier) {
    InfoPill(
        text = androidx.compose.ui.res.stringResource(R.string.chip_restart_required),
        modifier = modifier,
        icon = Icons.Filled.Refresh,
        containerColor = MaterialTheme.colorScheme.tertiaryContainer,
        contentColor = MaterialTheme.colorScheme.onTertiaryContainer,
    )
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
fun LoadingState(
    message: String,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.fillMaxWidth().padding(MaterialTheme.spacing.xxxl),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        LoadingIndicator(
            modifier = Modifier.size(56.dp),
            color = MaterialTheme.colorScheme.primary,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.xl))
        Text(
            text = message,
            style = MaterialTheme.typography.bodyLarge,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
fun ScanProgress(modifier: Modifier = Modifier, label: String) {
    Column(modifier = modifier.fillMaxWidth()) {
        LinearWavyProgressIndicator(modifier = Modifier.fillMaxWidth())
        Spacer(Modifier.height(MaterialTheme.spacing.md))
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
fun EmptyState(
    icon: ImageVector,
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
) {
    Column(
        modifier = modifier.fillMaxWidth().padding(horizontal = MaterialTheme.spacing.xxxl, vertical = MaterialTheme.spacing.sectionMd),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.primaryContainer,
            contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                modifier = Modifier.padding(MaterialTheme.spacing.xl).size(48.dp), // Ícone do estado vazio (48dp — dimensão de componente, não espaçamento).
            )
        }
        Spacer(Modifier.height(MaterialTheme.spacing.xl))
        Text(
            text = title,
            style = MaterialTheme.typography.headlineSmall,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.sm))
        Text(
            text = body,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        if (actionLabel != null && onAction != null) {
            Spacer(Modifier.height(MaterialTheme.spacing.xxl))
            Button(onClick = onAction) { Text(actionLabel) }
        }
    }
}

@Composable
fun ErrorState(
    title: String,
    body: String,
    onRetry: (() -> Unit)?,
    modifier: Modifier = Modifier,
    retryLabel: String = androidx.compose.ui.res.stringResource(R.string.action_retry),
) {
    Column(
        modifier = modifier.fillMaxWidth().padding(horizontal = MaterialTheme.spacing.xxxl, vertical = MaterialTheme.spacing.sectionMd),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(
            imageVector = Icons.Filled.Warning,
            contentDescription = null,
            modifier = Modifier.size(48.dp), // Ícone de estado vazio (48dp — exceção documentada em DESIGN_RULES.md).
            tint = MaterialTheme.colorScheme.error,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.lg))
        Text(
            text = title,
            style = MaterialTheme.typography.headlineSmall,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(MaterialTheme.spacing.sm))
        Text(
            text = body,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
        if (onRetry != null) {
            Spacer(Modifier.height(MaterialTheme.spacing.xxl))
            Button(onClick = onRetry) { Text(retryLabel) }
        }
    }
}

/**
 * Fileira de opções com FilterChip (M3 oficial) que QUEBRA em linhas
 * (FlowRow). Antes era um Row com rolagem horizontal: num drawer estreito
 * as últimas pílulas ficavam cortadas na borda sem o usuário saber que
 * dava para rolar (ex.: o "45 fps" cortado em Desempenho). Quebrando em
 * linhas, todas as opções ficam visíveis de uma vez. `icons` é opcional,
 * um por opção (null = sem ícone).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun OptionPillRow(
    options: List<String>,
    selectedIndex: Int,
    onSelected: (Int) -> Unit,
    modifier: Modifier = Modifier,
    icons: List<ImageVector?>? = null,
) {
    FlowRow(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = MaterialTheme.spacing.xs),
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
        verticalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
    ) {
        options.forEachIndexed { index, label ->
            key(index, label) {
                FilterChip(
                    selected = index == selectedIndex,
                    onClick = { onSelected(index) },
                    label = { Text(label) },
                    leadingIcon = icons?.getOrNull(index)?.let { icon ->
                        { Icon(icon, contentDescription = null) }
                    },
                    modifier = Modifier.height(48.dp),
                    shape = MaterialTheme.shapes.small,
                )
            }
        }
    }
}

@Composable
fun LabeledSlider(
    label: String,
    valueLabel: String,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Column(
        // Rótulo + valor falados junto com o controle: sem o merge, o
        // TalkBack lia o rótulo solto e o Slider anunciava só a fração do
        // intervalo ("53%"), não o valor real ("60%"). A ação de ajuste do
        // Slider sobrevive ao merge; o valor em texto continua visível.
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = MaterialTheme.spacing.xl, vertical = MaterialTheme.spacing.sm)
            .semantics(mergeDescendants = true) {
                contentDescription = "$label: $valueLabel"
            },
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text = label, style = MaterialTheme.typography.bodyLarge)
            Text(
                text = valueLabel,
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
            )
        }
        Spacer(Modifier.height(MaterialTheme.spacing.xs))
        content()
    }
}
