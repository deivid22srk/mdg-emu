/**
 * Shell visual: escolhe a tela da rota atual e desenha as abas superiores
 * (barra inferior no telefone, rail à esquerda em telas largas >= 600dp),
 * espelhando o Scaffold/ShortNavigationBar/WideNavigationRail do Compose.
 */
import React from 'react';
import {Pressable, StyleSheet, Text, View, useWindowDimensions} from 'react-native';
import {AppLogo} from '../components/AppLogo';
import {Icon} from '../components/Icon';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {ROUTE_LIBRARY, ROUTE_SETTINGS, TOP_ROUTES, useNavigation} from './navigation';
import type {RootRoute} from '../types/mdg';
import {LibraryScreen} from '../screens/LibraryScreen';
import {DetailsScreen} from '../screens/DetailsScreen';
import {SettingsScreen} from '../screens/SettingsScreen';
import {SettingsCategoryScreen} from '../screens/SettingsCategoryScreen';
import {GameSettingsScreen} from '../screens/GameSettingsScreen';
import {ConvertScreen} from '../screens/ConvertScreen';
import {ControlsScreen} from '../screens/ControlsScreen';
import {FoldersScreen} from '../screens/FoldersScreen';
import {SavesScreen} from '../screens/SavesScreen';
import {AboutScreen} from '../screens/AboutScreen';
import {OnboardingScreen} from '../screens/OnboardingScreen';
import {useSnapshotOrDefault} from '../store/useMdgStore';

const WIDE_BREAKPOINT = 600;

const TABS: Array<{route: RootRoute; labelKey: string; icon: 'home' | 'settings'}> = [
  {route: ROUTE_LIBRARY, labelKey: 'nav_library', icon: 'home'},
  {route: ROUTE_SETTINGS, labelKey: 'nav_settings', icon: 'settings'},
];

export function Shell(): React.JSX.Element {
  const {current, navigateTop} = useNavigation();
  const {palette, spacing, radius} = useTheme();
  const {width} = useWindowDimensions();
  const snapshot = useSnapshotOrDefault();
  const wide = width >= WIDE_BREAKPOINT;
  const isTop = TOP_ROUTES.includes(current.name);

  // Onboarding substitui o shell inteiro (como no app Compose).
  if (!snapshot.settings.onboardingDone) {
    return <OnboardingScreen />;
  }

  const screen = renderRoute(current);

  return (
    <View style={[styles.root, {backgroundColor: palette.background}]}>
      <View style={styles.body}>
        {wide && isTop && (
          <View
            style={[
              styles.rail,
              {
                backgroundColor: palette.background,
                borderRightColor: palette.border,
                paddingTop: spacing.lg,
                gap: spacing.sm + 4,
                paddingBottom: spacing.lg,
              },
            ]}>
            <View style={{paddingHorizontal: spacing.md, marginBottom: spacing.md}}>
              <AppLogo size={48} />
            </View>
            {TABS.map(tab => {
              const active = current.name === tab.route.name;
              return (
                <Pressable
                  key={tab.route.name}
                  accessibilityRole="tab"
                  accessibilityState={{selected: active}}
                  accessibilityLabel={t(tab.labelKey)}
                  onPress={() => navigateTop(tab.route)}
                  style={({pressed}) => [
                    styles.railItem,
                    {
                      borderRadius: radius.md,
                      marginHorizontal: spacing.md,
                      opacity: pressed ? 0.7 : 1,
                      backgroundColor: active ? palette.accentSoft : 'transparent',
                    },
                  ]}>
                  <Icon
                    name={tab.icon}
                    size={20}
                    color={active ? palette.accent : palette.textSecondary}
                    label={null}
                  />
                  <Text
                    style={{
                      color: active ? palette.accent : palette.textSecondary,
                      fontSize: 12,
                      fontWeight: active ? '600' : '400',
                    }}
                    numberOfLines={1}>
                    {t(tab.labelKey)}
                  </Text>
                </Pressable>
              );
            })}
          </View>
        )}
        <View style={styles.flex1}>{screen}</View>
      </View>
      {!wide && isTop && (
        <View
          style={[
            styles.tabbar,
            {
              backgroundColor: palette.surface,
              borderTopColor: palette.border,
              paddingBottom: snapshot.insets.bottom + 6,
            },
          ]}>
          {TABS.map(tab => {
            const active = current.name === tab.route.name;
            return (
              <Pressable
                key={tab.route.name}
                accessibilityRole="tab"
                accessibilityState={{selected: active}}
                accessibilityLabel={t(tab.labelKey)}
                onPress={() => navigateTop(tab.route)}
                style={({pressed}) => [{opacity: pressed ? 0.7 : 1}]}>
                <View style={styles.tab}>
                  <Icon
                    name={tab.icon}
                    size={21}
                    color={active ? palette.accent : palette.textTertiary}
                    label={null}
                  />
                  <Text
                    style={{
                      color: active ? palette.accent : palette.textTertiary,
                      fontSize: 11.5,
                      fontWeight: active ? '600' : '400',
                    }}>
                    {t(tab.labelKey)}
                  </Text>
                </View>
              </Pressable>
            );
          })}
        </View>
      )}
    </View>
  );
}

function renderRoute(route: RootRoute): React.JSX.Element {
  switch (route.name) {
    case 'library':
      return <LibraryScreen />;
    case 'details':
      return <DetailsScreen />;
    case 'settings':
      return <SettingsScreen />;
    case 'settingsCategory':
      return <SettingsCategoryScreen segment={route.segment} />;
    case 'gameSettings':
      return <GameSettingsScreen />;
    case 'convert':
      return <ConvertScreen />;
    case 'controls':
      return <ControlsScreen />;
    case 'folders':
      return <FoldersScreen />;
    case 'saves':
      return <SavesScreen />;
    case 'about':
      return <AboutScreen />;
    default:
      return <LibraryScreen />;
  }
}

const styles = StyleSheet.create({
  root: {
    flex: 1,
  },
  body: {
    flex: 1,
    flexDirection: 'row',
  },
  flex1: {
    flex: 1,
  },
  rail: {
    width: 92,
    borderRightWidth: 1,
  },
  railItem: {
    flexDirection: 'column',
    alignItems: 'center',
    gap: 4,
    paddingVertical: 10,
    paddingHorizontal: 8,
  },
  tabbar: {
    flexDirection: 'row',
    borderTopWidth: 1,
    paddingTop: 6,
  },
  tab: {
    flex: 1,
    alignItems: 'center',
    justifyContent: 'center',
    gap: 2,
    minHeight: 52,
  },
});
