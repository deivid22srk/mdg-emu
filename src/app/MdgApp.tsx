/**
 * Entrada do app RN: carrega strings, conecta o store à ponte nativa e
 * desenha o shell (ou a tela de boot enquanto o estado inicial não chega).
 * O BackHandler global da raiz cuida do voltar quando a pilha tem > 1 tela.
 */
import React, {useEffect} from 'react';
import {BackHandler, StatusBar, View} from 'react-native';
import {AppLogo} from '../components/AppLogo';
import {LoadingState} from '../components/Feedback';
import {MdgThemeProvider, useTheme} from '../hooks/useTheme';
import {loadStrings} from '../native/MdgStrings';
import {NavigationProvider, useNavigation} from '../navigation/navigation';
import {Shell} from '../navigation/Shell';
import {useMdgStore} from '../store/useMdgStore';

export function MdgApp(): React.JSX.Element {
  return (
    <MdgThemeProvider>
      <Root />
    </MdgThemeProvider>
  );
}

function Root(): React.JSX.Element {
  const connect = useMdgStore(state => state.connect);
  const ready = useMdgStore(state => state.ready);
  const snapshot = useMdgStore(state => state.snapshot);

  useEffect(() => connect(), [connect]);
  useEffect(() => {
    void loadStrings();
  }, []);

  return (
    <NavigationProvider>
      <BootGate ready={ready && snapshot != null}>
        <Shell />
      </BootGate>
    </NavigationProvider>
  );
}

/** Gate de boot: logo + progresso (equivale ao BootScreen do Compose). */
function BootGate({
  ready,
  children,
}: {
  ready: boolean;
  children: React.ReactNode;
}): React.JSX.Element {
  const {palette} = useTheme();
  // BackHandler da raiz: consome o voltar apenas quando a pilha do shell
  // tem mais de uma tela; dentro do jogo, o container nativo tem prioridade.
  const {pop, stack} = useNavigation();
  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      if (stack.length > 1) {
        pop();
        return true;
      }
      return false;
    });
    return () => subscription.remove();
  }, [pop, stack.length]);

  if (!ready) {
    return (
      <View
        style={{
          flex: 1,
          alignItems: 'center',
          justifyContent: 'center',
          backgroundColor: palette.background,
          gap: 32,
        }}>
        <StatusBar barStyle={palette.mode === 'dark' ? 'light-content' : 'dark-content'} />
        <AppLogo size={56} />
        <View style={{width: 160}}>
          <LoadingState />
        </View>
      </View>
    );
  }
  return (
    <>
      <StatusBar barStyle={palette.mode === 'dark' ? 'light-content' : 'dark-content'} />
      {children}
    </>
  );
}
