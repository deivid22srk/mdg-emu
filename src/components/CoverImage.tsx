/**
 * Capa do jogo: imagem do cache (file://) quando existe; senão, um avatar
 * com as iniciais do jogo sobre a cor de superfície variante.
 */
import React from 'react';
import {Image, StyleSheet, Text, View} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import type {GameEntry} from '../types/mdg';

export function CoverImage({
  game,
  width,
  height,
  iconOnly = false,
}: {
  game: GameEntry;
  width: number;
  height?: number;
  iconOnly?: boolean;
}): React.JSX.Element {
  const {palette, radius, typography} = useTheme();
  const w = Math.round(width);
  const h = Math.round(height ?? width * 1.4);
  const source = (iconOnly ? game.iconImage : game.coverImage ?? game.iconImage) ?? null;
  const imageStyle = {width: w, height: h, borderRadius: radius.md};

  if (source != null && source.length > 0) {
    return (
      <Image
        source={{uri: source}}
        style={[styles.image, imageStyle, {backgroundColor: palette.surfaceVariant}]}
        resizeMode="cover"
        accessibilityLabel={game.name}
        fadeDuration={120}
      />
    );
  }

  return (
    <View
      style={[
        styles.placeholder,
        imageStyle,
        {backgroundColor: palette.surfaceVariant},
      ]}
      accessible={true}
      accessibilityLabel={game.name}>
      <Text style={[typography.display, {color: palette.textTertiary, fontSize: Math.min(28, w / 3)}]}>
        {game.initials}
      </Text>
    </View>
  );
}

const styles = StyleSheet.create({
  image: {},
  placeholder: {
    alignItems: 'center',
    justifyContent: 'center',
  },
});
