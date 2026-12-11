/**
 * Strings do resources: o hook garante que o cache do módulo nativo já foi
 * carregado antes da primeira renderização das telas.
 */
import {loadStrings, t} from '../native/MdgStrings';

export function useStrings(): (key: string) => string {
  // loadStrings é idempotente e cacheado; telas chamam t() síncrono.
  void loadStrings();
  return t;
}

export {t};
