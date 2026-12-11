/**
 * Strings i18n vindas do resources Android (values/strings.xml pt-BR e
 * values-en/strings.xml). O idioma segue o sistema / app language — mesmo
 * comportamento do app atual. O módulo nativo `MdgStrings` devolve o mapa
 * da localidade vigente; enquanto carrega, usamos um fallback mínimo.
 */
import {NativeModules} from 'react-native';

interface RawMdgStringsModule {
  getLocale(): Promise<string>;
  getStrings(): Promise<Record<string, string>>;
}

const raw = NativeModules.MdgStrings as RawMdgStringsModule | undefined;

const fallback: Record<string, string> = {
  app_name: 'MDG Emu',
};

let cache: Record<string, string> = {...fallback};
let loading: Promise<Record<string, string>> | null = null;

/** Carrega (uma única vez) as strings da localidade atual do resources. */
export function loadStrings(): Promise<Record<string, string>> {
  if (loading == null) {
    loading =
      raw?.getStrings().then(map => {
        cache = {...fallback, ...map};
        return cache;
      }) ?? Promise.resolve(cache);
  }
  return loading;
}

/** Chave de string do resources; o nome é o mesmo do XML (`app_name` etc.). */
export type StringKey = string;

export function t(key: StringKey): string {
  return cache[key] ?? key;
}

export function strings(): Record<string, string> {
  return cache;
}

export function getLocale(): Promise<string> {
  return raw?.getLocale() ?? Promise.resolve('pt-BR');
}
