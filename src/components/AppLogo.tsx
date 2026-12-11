/**
 * Logo do MDG Emu (quadro + rombo), desenhada com o mesmo conjunto de
 * ícones — leve e consistente entre temas.
 */
import React from 'react';
import {StyleSheet, View} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {Icon} from './Icon';

export function AppLogo({size = 40}: {size?: number}): React.JSX.Element {
  const {palette, radius} = useTheme();
  return (
    <View
      style={[
        styles.logo,
        {
          width: size,
          height: size,
          borderRadius: radius.lg,
          backgroundColor: palette.accent,
        },
      ]}
      accessible={true}
      accessibilityLabel="MDG Emu">
      <Icon name="box" size={Math.round(size * 0.52)} color={palette.onAccent} label={null} />
    </View>
  );
}

const styles = StyleSheet.create({
  logo: {
    alignItems: 'center',
    justifyContent: 'center',
  },
});
