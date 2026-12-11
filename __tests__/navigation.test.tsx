/**
 * Testes de navegação: push/pop/navigateTop com react-test-renderer + act.
 */
import React from 'react';
import {act, create} from 'react-test-renderer';
import {NavigationProvider, useNavigation, ROUTE_SETTINGS} from '../src/navigation/navigation';

type NavApi = ReturnType<typeof useNavigation>;

let api: NavApi | null = null;

function Probe(): React.JSX.Element {
  api = useNavigation();
  return <></>;
}

async function mount(): Promise<void> {
  await act(async () => {
    create(
      <NavigationProvider>
        <Probe />
      </NavigationProvider>,
    );
  });
}

describe('NavigationProvider', () => {
  beforeEach(() => {
    api = null;
  });

  it('começa na biblioteca', async () => {
    await mount();
    expect(api?.current.name).toBe('library');
    expect(api?.stack).toHaveLength(1);
  });

  it('push empilha e pop desempilha', async () => {
    await mount();
    await act(async () => {
      api?.push({name: 'details'});
    });
    expect(api?.stack).toHaveLength(2);
    expect(api?.current.name).toBe('details');
    await act(async () => {
      api?.pop();
    });
    expect(api?.current.name).toBe('library');
  });

  it('pop na raiz devolve false', async () => {
    await mount();
    let popped: boolean | undefined = undefined;
    await act(async () => {
      popped = api?.pop();
    });
    expect(popped).toBe(false);
    expect(api?.stack).toHaveLength(1);
  });

  it('navigateTop reseta para a rota alvo', async () => {
    await mount();
    await act(async () => {
      api?.push({name: 'details'});
      api?.push({name: 'saves'});
    });
    expect(api?.stack).toHaveLength(3);
    await act(async () => {
      api?.navigateTop(ROUTE_SETTINGS);
    });
    expect(api?.current.name).toBe('settings');
    expect(api?.stack).toHaveLength(1);
  });

  it('push duplicado não empilha duas vezes', async () => {
    await mount();
    await act(async () => {
      api?.push({name: 'details'});
    });
    await act(async () => {
      api?.push({name: 'details'});
    });
    expect(api?.stack).toHaveLength(2);
  });
});
