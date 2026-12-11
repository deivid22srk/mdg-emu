/** Testes da paleta e resolução de tema. */
import {
  amoledPalette,
  applyAccent,
  darkPalette,
  lighten,
  darken,
  relativeLuminance,
} from '../src/theme/palette';
import {resolvePalette} from '../src/hooks/useTheme';

describe('resolvePalette', () => {
  it('modo system segue o scheme', () => {
    expect(resolvePalette('system', 'dark').mode).toBe('dark');
    expect(resolvePalette('system', 'light').mode).toBe('light');
    expect(resolvePalette('system', null).mode).toBe('light');
  });

  it('modos explícitos vencem o sistema', () => {
    expect(resolvePalette('light', 'dark').mode).toBe('light');
    expect(resolvePalette('dark', 'light').mode).toBe('dark');
    expect(resolvePalette('amoled', 'light').background).toBe('#000000');
  });
});

describe('applyAccent', () => {
  it('sem acento devolve a paleta base', () => {
    expect(applyAccent(darkPalette, null)).toBe(darkPalette);
  });

  it('aplica acento dinâmico com contraste', () => {
    const themed = applyAccent(darkPalette, '#4F46E5');
    expect(themed.accent).not.toBe(darkPalette.accent);
    // No escuro, o acento dinâmico deve ficar mais claro que o original.
    expect(relativeLuminance(themed.accent)).toBeGreaterThan(relativeLuminance('#4F46E5'));
  });

  it('AMOLED mantém fundo preto com acento aplicado', () => {
    const themed = applyAccent(amoledPalette, '#FF5722');
    expect(themed.background).toBe('#000000');
    expect(themed.accent).not.toBe(amoledPalette.accent);
  });
});

describe('lighten/darken', () => {
  it('branco e preto são extremos', () => {
    expect(lighten('#000000', 1)).toBe('#ffffff');
    expect(darken('#ffffff', 1)).toBe('#000000');
  });

  it('hex inválido volta sem mudança', () => {
    expect(lighten('zzz', 0.5)).toBe('zzz');
  });
});
