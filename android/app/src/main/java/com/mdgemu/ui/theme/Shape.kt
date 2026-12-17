// Formas do MDG Emu — âncora Material You (ver DESIGN_RULES.md).
// Raios expressivos já em uso no app (mais generosos que o padrão do
// Material 3, que seria 4/8/12/16/28): botões em pílula, cards em `large`,
// sheets em `extraLarge` nos cantos superiores. Nenhum RoundedCornerShape
// com valor solto pode aparecer fora deste arquivo — use
// MaterialTheme.shapes.*. Exceção documentada: `RoundedCornerShape(50)`
// (percentual, não dp) é a convenção do Material 3 para pílulas e continua
// permitida onde o componente precisa de formato pílula.

package com.mdgemu.ui.theme

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Shapes
import androidx.compose.ui.unit.dp

val MdgShapes = Shapes(
    extraSmall = RoundedCornerShape(6.dp),
    small = RoundedCornerShape(10.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(22.dp),
    largeIncreased = RoundedCornerShape(28.dp),
    extraLarge = RoundedCornerShape(32.dp),
    extraLargeIncreased = RoundedCornerShape(38.dp),
    extraExtraLarge = RoundedCornerShape(44.dp),
)
