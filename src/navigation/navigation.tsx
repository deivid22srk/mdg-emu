/**
 * Navegação tipada leve (RN puro, sem dependências nativas).
 *
 * Espelha o NavHost do app Compose:
 * - stack: push/pop para telas internas (detalhes, configurações do jogo…);
 * - abas superiores: Biblioteca e Configurações (barra inferior no telefone,
 *   rail à esquerda em telas >= 600dp);
 * - `navigateTop` volta à raiz antes de abrir (comportamento do Compose).
 */
import React, {createContext, useCallback, useContext, useMemo, useState} from 'react';
import type {RootRoute} from '../types/mdg';

export interface NavigationApi {
  stack: RootRoute[];
  current: RootRoute;
  push: (route: RootRoute) => void;
  replace: (route: RootRoute) => void;
  pop: () => boolean;
  navigateTop: (route: RootRoute) => void;
  popTo: (name: RootRoute['name']) => void;
}

const NavContext = createContext<NavigationApi | null>(null);

const LIBRARY: RootRoute = {name: 'library'};
const SETTINGS: RootRoute = {name: 'settings'};

export const TOP_ROUTES: readonly string[] = ['library', 'settings'];

export function NavigationProvider({children}: {children: React.ReactNode}): React.JSX.Element {
  const [stack, setStack] = useState<RootRoute[]>([LIBRARY]);

  const push = useCallback((route: RootRoute) => {
    setStack(previous => {
      const top = previous[previous.length - 1];
      // Evita empilhar a mesma rota duas vezes (double-tap).
      if (top != null && top.name === route.name) {
        if (route.name === 'settingsCategory' && top.name === 'settingsCategory') {
          return [...previous.slice(0, -1), route];
        }
        return previous;
      }
      return [...previous, route];
    });
  }, []);

  const replace = useCallback((route: RootRoute) => {
    setStack(previous => [...previous.slice(0, -1), route]);
  }, []);

  const pop = useCallback((): boolean => {
    let popped = false;
    setStack(previous => {
      if (previous.length <= 1) {
        return previous;
      }
      popped = true;
      return previous.slice(0, -1);
    });
    return popped;
  }, []);

  const navigateTop = useCallback((route: RootRoute) => {
    setStack(previous => {
      // Do topo para a raiz: se a rota já existe na pilha, volta a ela.
      const index = previous.findIndex(entry => entry.name === route.name);
      if (index > 0) {
        return previous.slice(0, index + 1);
      }
      return [route];
    });
  }, []);

  const popTo = useCallback((name: RootRoute['name']) => {
    setStack(previous => {
      const index = previous.findIndex(entry => entry.name === name);
      if (index >= 0) {
        return previous.slice(0, index + 1);
      }
      return previous;
    });
  }, []);

  const current = stack[stack.length - 1] ?? LIBRARY;

  const api = useMemo<NavigationApi>(
    () => ({stack, current, push, replace, pop, navigateTop, popTo}),
    [stack, current, push, replace, pop, navigateTop, popTo],
  );

  return <NavContext.Provider value={api}>{children}</NavContext.Provider>;
}

export function useNavigation(): NavigationApi {
  const api = useContext(NavContext);
  if (api == null) {
    throw new Error('useNavigation deve ser usado dentro de NavigationProvider');
  }
  return api;
}

export const ROUTE_LIBRARY = LIBRARY;
export const ROUTE_SETTINGS = SETTINGS;
