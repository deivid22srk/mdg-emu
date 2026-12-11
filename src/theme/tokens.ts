/**
 * Tokens de design: espaçamento, raios, tipografia e sombras. Nada de
 * valores soltos nas telas — todo número visual passa por aqui.
 */

export const spacing = {
  xs: 4,
  sm: 8,
  md: 16,
  lg: 24,
  xl: 32,
  xxl: 48,
} as const;

export const radius = {
  sm: 10,
  md: 14,
  lg: 20,
  xl: 28,
  full: 999,
} as const;

export const typography = {
  /** Título grande de tela (28/700). */
  display: {fontSize: 28, lineHeight: 36, fontWeight: '700' as const},
  /** Título de seção (20/600). */
  title: {fontSize: 20, lineHeight: 28, fontWeight: '600' as const},
  /** Título de item de lista (16/500). */
  itemTitle: {fontSize: 16, lineHeight: 22, fontWeight: '500' as const},
  /** Corpo (15/400). */
  body: {fontSize: 15, lineHeight: 22, fontWeight: '400' as const},
  /** Corpo menor (13/400). */
  bodySmall: {fontSize: 13, lineHeight: 18, fontWeight: '400' as const},
  /** Rótulos/badges (12/500, caixa alta espaçada opcional). */
  label: {fontSize: 12, lineHeight: 16, fontWeight: '500' as const},
} as const;

/** Alvo mínimo de toque (Material/A11y). */
export const minTouchTarget = 48;

export const elevation = {
  /** Sombra sutil para cartões (iOS + Android). */
  card: {
    shadowColor: '#000000',
    shadowOpacity: 0.08,
    shadowRadius: 12,
    shadowOffset: {width: 0, height: 4},
    elevation: 2,
  },
  /** Sombra para elementos flutuantes (FAB, dialogs). */
  float: {
    shadowColor: '#000000',
    shadowOpacity: 0.16,
    shadowRadius: 20,
    shadowOffset: {width: 0, height: 8},
    elevation: 8,
  },
} as const;
