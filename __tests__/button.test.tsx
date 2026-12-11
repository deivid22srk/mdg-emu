/**
 * Smoke test de componente com React Native Testing Library: o Button
 * renderiza acessível e dispara onPress. O preset @react-native/jest-preset
 * já provê os mocks do RN; só preenchemos os módulos nativos do app.
 */
import React from 'react';
import {fireEvent, render} from '@testing-library/react-native';
import {NativeModules} from 'react-native';

(NativeModules as Record<string, unknown>).MdgBridge = {
  getState: jest.fn(),
  addListener: jest.fn(),
  removeListeners: jest.fn(),
};
(NativeModules as Record<string, unknown>).MdgStrings = {
  getStrings: jest.fn(() => Promise.resolve({})),
  getLocale: jest.fn(() => Promise.resolve('pt-BR')),
};

import {Button} from '../src/components/Button';
import {MdgThemeProvider} from '../src/hooks/useTheme';
import {useMdgStore} from '../src/store/useMdgStore';

describe('Button (RNTL)', () => {
  it('renderiza com o título acessível e dispara onPress', async () => {
    useMdgStore.setState({snapshot: null, ready: true});
    const onPress = jest.fn();
    const screen = await render(
      <MdgThemeProvider>
        <Button title="Jogar" onPress={onPress} />
      </MdgThemeProvider>,
    );
    const button = screen.getByLabelText('Jogar');
    expect(button).toBeTruthy();
    fireEvent.press(button);
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it('loading desabilita o toque', async () => {
    useMdgStore.setState({snapshot: null, ready: true});
    const onPress = jest.fn();
    const screen = await render(
      <MdgThemeProvider>
        <Button title="Jogar" onPress={onPress} loading={true} />
      </MdgThemeProvider>,
    );
    const button = screen.getByLabelText('Jogar');
    fireEvent.press(button);
    expect(onPress).not.toHaveBeenCalled();
  });
});
