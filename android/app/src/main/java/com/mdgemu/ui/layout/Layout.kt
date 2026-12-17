@file:OptIn(
    androidx.compose.material3.ExperimentalMaterial3ExpressiveApi::class,
    androidx.compose.material3.ExperimentalMaterial3Api::class,
)

// Sistema de layout do MDG Emu (rodada 4) — o esqueleto comum a todas as
// telas. Nasceu da auditoria da rodada 3: cada tela montava seu próprio
// Scaffold, sua própria largura de conteúdo e seu próprio cabeçalho de
// seção, o que produzia hierarquia inconsistente (o visual "genérico").
// Três primitivas resolvem isso e nenhuma tela deve repetir esse trabalho:
//
//   MdgScreenScaffold — Scaffold + TopAppBar (flexível quando há subtítulo)
//                       + slot de FAB + snackbar, com insets zerados.
//   MdgContentColumn  — coluna de conteúdo padrão: centrada, limitada a
//                       840dp (tablet), scroll vertical, ritmo xl/lg.
//   SectionHeader     — rótulo de grupo + ação opcional ("ver todas"),
//                       marcado como heading para o TalkBack.
//
// Nenhum valor de espaçamento/cor/forma vive aqui: tudo vem dos tokens
// (MaterialTheme.spacing/shapes/colorScheme), conforme DESIGN_RULES.md.

package com.mdgemu.ui.layout

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LargeFlexibleTopAppBar
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarScrollBehavior
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.mdgemu.R
import com.mdgemu.ui.theme.spacing

/**
 * Scaffold padrão das telas de nível superior. Com [subtitle], usa
 * [LargeFlexibleTopAppBar] (hero de tela); sem, [TopAppBar] compacta.
 * [scrollBehavior] liga a barra ao scroll do conteúdo — passe o mesmo
 * objeto ao conteúdo via `nestedScroll(scrollBehavior.nestedScrollConnection)`,
 * o que [MdgContentColumn] já faz quando recebe o comportamento.
 */
@Composable
fun MdgScreenScaffold(
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    onBack: (() -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
    scrollBehavior: TopAppBarScrollBehavior? = null,
    snackbarHostState: SnackbarHostState? = null,
    floatingActionButton: @Composable () -> Unit = {},
    content: @Composable (PaddingValues) -> Unit,
) {
    Scaffold(
        modifier = modifier,
        contentWindowInsets = WindowInsets(0, 0, 0, 0),
        snackbarHost = { snackbarHostState?.let { SnackbarHost(it) } },
        floatingActionButton = floatingActionButton,
        topBar = {
            val titleSemantics: Modifier = Modifier.semantics { heading() }
            if (subtitle != null) {
                LargeFlexibleTopAppBar(
                    title = { Text(title, modifier = titleSemantics) },
                    subtitle = { Text(subtitle) },
                    navigationIcon = { BackArrow(onBack) },
                    actions = actions,
                    scrollBehavior = scrollBehavior,
                )
            } else {
                TopAppBar(
                    title = { Text(title, modifier = titleSemantics) },
                    navigationIcon = { BackArrow(onBack) },
                    actions = actions,
                    scrollBehavior = scrollBehavior,
                )
            }
        },
    ) { inner ->
        content(inner)
    }
}

/** Ícone de volta do scaffold; slot vazio quando a tela não tem volta. */
@Composable
private fun BackArrow(onBack: (() -> Unit)?) {
    if (onBack != null) {
        IconButton(onClick = onBack) {
            Icon(
                Icons.AutoMirrored.Filled.ArrowBack, // AutoMirrored: espelha em RTL.
                contentDescription = stringResource(R.string.action_back),
            )
        }
    }
}

/**
 * Coluna de conteúdo padrão: centrada e limitada a 840dp em telas largas
 * (breakpoint documentado), com scroll vertical, respiro horizontal xl,
 * folga inferior de seção (sectionXl, acima de barras/FAB) e ritmo lg
 * entre blocos. [topBarScrollBehavior] deve ser o mesmo objeto passado ao
 * scaffold para a barra colapsar com o scroll.
 */
@Composable
fun MdgContentColumn(
    inner: PaddingValues,
    modifier: Modifier = Modifier,
    scrollBehavior: TopAppBarScrollBehavior? = null,
    verticalArrangement: Arrangement.Vertical = Arrangement.spacedBy(MaterialTheme.spacing.lg),
    content: @Composable ColumnScope.() -> Unit,
) {
    val scroll = rememberScrollState()
    val base = Modifier
        .fillMaxSize()
        .padding(inner)
    // R-02 do crítico (rodada 7): o parâmetro modifier agora É aplicado —
    // antes era declarado e descartado, e o único chamador que o usava
    // (captura de tecla do gamepad físico) ficava silenciosamente sem
    // efeito, além de requestFocus num requester nunca anexado.
    Column(
        modifier = (if (scrollBehavior != null) {
            base.nestedScroll(scrollBehavior.nestedScrollConnection)
        } else {
            base
        })
            .then(modifier)
            .mdgContentWidth()
            .verticalScroll(scroll)
            // Ritmo do conteúdo: topo curto (lg) para não criar zona morta
            // sob a barra; folga inferior de seção (sectionXl) para barras e
            // FAB — o sectionXl é folga INFERIOR por definição (Spacing.kt).
            .padding(horizontal = MaterialTheme.spacing.xl)
            .padding(top = MaterialTheme.spacing.lg, bottom = MaterialTheme.spacing.sectionXl),
        verticalArrangement = verticalArrangement,
        content = content,
    )
}

/**
 * Largura de conteúdo padrão do app: limitada a 840dp em telas largas
 * (breakpoint documentado) e centrada. Use em qualquer tela que monte
 * layout próprio (ex.: pager do onboarding) para não reimplementar a regra.
 */
fun Modifier.mdgContentWidth(): Modifier =
    widthIn(max = 840.dp).wrapContentWidth(Alignment.CenterHorizontally)

/**
 * Cabeçalho de grupo de conteúdo: rótulo + ação opcional à direita
 * (ex.: "ver todas"). É o oposto do visual "card genérico": o grupo é
 * anunciado fora do card, em [labelLarge] sobre [onSurfaceVariant], e o
 * TalkBack recebe heading para navegar entre grupos.
 */
@Composable
fun SectionHeader(
    title: String,
    modifier: Modifier = Modifier,
    action: (@Composable RowScope.() -> Unit)? = null,
) {
    Row(
        modifier = modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(MaterialTheme.spacing.sm),
    ) {
        Text(
            text = title,
            modifier = Modifier
                .weight(1f)
                .semantics { heading() },
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        action?.invoke(this)
    }
}
