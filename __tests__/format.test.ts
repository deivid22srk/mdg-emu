/** Testes dos utilitários puros (sem RN). */
import {
  compareGroupNames,
  filterGames,
  formatBytes,
  formatCount,
  progressRatio,
} from '../src/utils/format';

describe('formatBytes', () => {
  it('formata bytes, KB e MB', () => {
    expect(formatBytes(0)).toBe('0 B');
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1024)).toBe('1,0 KB');
    expect(formatBytes(1536)).toBe('1,5 KB');
    expect(formatBytes(830 * 1024 * 1024)).toBe('830 MB');
    expect(formatBytes(1.2 * 1024 ** 3)).toBe('1,2 GB');
  });
});

describe('formatCount', () => {
  it('abrevia contagens grandes', () => {
    expect(formatCount(999)).toBe('999');
    expect(formatCount(1_000)).toBe('1,0k');
    expect(formatCount(1_200_000)).toBe('1,2M');
    expect(formatCount(2_500_000_000)).toBe('2,5B');
  });
});

describe('progressRatio', () => {
  it('mantém 0..1 e trata divisão por zero', () => {
    expect(progressRatio(50, 100)).toBe(0.5);
    expect(progressRatio(0, 0)).toBe(0);
    expect(progressRatio(200, 100)).toBe(1);
    expect(progressRatio(-10, 100)).toBe(0);
  });
});

describe('filterGames', () => {
  const games = [
    {name: 'Antz Racing', relativeExe: 'Cfn Antz/antz.exe'},
    {name: 'Batman', relativeExe: 'Batman/batman.exe'},
    {name: 'Hello World', relativeExe: 'Hello/hello.exe'},
  ];

  it('devolve tudo quando a busca é vazia', () => {
    expect(filterGames(games, '')).toHaveLength(3);
  });

  it('ranqueia prefixo do nome primeiro', () => {
    const result = filterGames(games, 'bat');
    expect(result[0]?.name).toBe('Batman');
  });

  it('filtra por caminho quando o nome não casa', () => {
    const result = filterGames(games, 'hello');
    expect(result).toHaveLength(1);
    expect(result[0]?.name).toBe('Hello World');
  });

  it('sem resultados devolve lista vazia', () => {
    expect(filterGames(games, 'zzz')).toHaveLength(0);
  });
});

describe('compareGroupNames', () => {
  it('ordena case-insensitive', () => {
    const sorted = ['Batman', 'antz', 'Zed'].sort(compareGroupNames);
    expect(sorted).toEqual(['antz', 'Batman', 'Zed']);
  });
});
