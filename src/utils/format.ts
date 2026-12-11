/**
 * Utilitários puros (testáveis em Jest sem RN).
 */

/** Formata bytes como "1,2 GB" / "830 MB" (pt-BR usa vírgula). */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return '0 B';
  }
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const value = bytes / 1024 ** exp;
  const digits = value >= 100 || exp === 0 ? 0 : 1;
  return `${value.toFixed(digits).replace('.', ',')} ${units[exp] ?? 'B'}`;
}

/** Formata contagens grandes: 1_200_000 -> "1,2M". */
export function formatCount(value: number): string {
  if (value >= 1_000_000_000) {
    return `${(value / 1_000_000_000).toFixed(1).replace('.', ',')}B`;
  }
  if (value >= 1_000_000) {
    return `${(value / 1_000_000).toFixed(1).replace('.', ',')}M`;
  }
  if (value >= 1_000) {
    return `${(value / 1_000).toFixed(1).replace('.', ',')}k`;
  }
  return String(value);
}

/** Progresso 0..1 seguro (divisão por zero e inversões tratadas). */
export function progressRatio(written: number, total: number): number {
  if (total <= 0) {
    return 0;
  }
  return Math.min(Math.max(written / total, 0), 1);
}

/**
 * Filtra e ordena jogos por busca: prefixo no nome > prefixo no caminho >
 * substring. Sem busca, a ordem da biblioteca é mantida.
 */
export function filterGames<T extends {name: string; relativeExe: string}>(
  games: readonly T[],
  query: string,
): T[] {
  const q = query.trim().toLowerCase();
  if (q.length === 0) {
    return [...games];
  }
  const scored: Array<{item: T; rank: number}> = [];
  for (const item of games) {
    const name = item.name.toLowerCase();
    const path = item.relativeExe.toLowerCase();
    let rank = -1;
    if (name.startsWith(q)) {
      rank = 0;
    } else if (path.startsWith(q)) {
      rank = 1;
    } else if (name.includes(q) || path.includes(q)) {
      rank = 2;
    }
    if (rank >= 0) {
      scored.push({item, rank});
    }
  }
  scored.sort((a, b) => {
    if (a.rank !== b.rank) {
      return a.rank - b.rank;
    }
    return a.item.name.localeCompare(b.item.name);
  });
  return scored.map(entry => entry.item);
}

/** Ordena nomes de grupos mantendo maiúsculas/minúsculas juntas. */
export function compareGroupNames(a: string, b: string): number {
  return a.localeCompare(b, undefined, {sensitivity: 'base'});
}
