/**
 * Estrutura de tela: container com insets, cabeçalho (título + volta) e
 * rolagem padrão. Toda tela do shell usa este esqueleto.
 */
import React from 'react';
import {
  ScrollView,
  StyleSheet,
  Text,
  View,
  type ScrollViewProps,
} from 'react-native';
import {Pressable} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import {Icon} from './Icon';

export interface ScreenProps {
  title?: string;
  /** Mostra o botão de voltar (chame também no BackHandler do JS). */
  onBack?: () => void;
  children: React.ReactNode;
  /** Conteúdo do canto direito do cabeçalho (ex.: ações). */
  headerTrailing?: React.ReactNode;
  /** Esconde a rolagem (telas que gerenciam o próprio scroll). */
  scroll?: boolean;
  scrollViewProps?: Omit<ScrollViewProps, 'children'>;
  footer?: React.ReactNode;
}

export function Screen({
  title,
  onBack,
  children,
  headerTrailing,
  scroll = true,
  scrollViewProps,
  footer,
}: ScreenProps): React.JSX.Element {
  const {palette, spacing, typography} = useTheme();
  const insets = useSnapshotOrDefault().insets;

  return (
    <View
      style={[
        styles.root,
        {
          backgroundColor: palette.background,
          paddingTop: insets.top,
          paddingLeft: insets.left,
          paddingRight: insets.right,
        },
      ]}>
      {(title != null || onBack != null || headerTrailing != null) && (
        <View style={[styles.header, {height: 56, paddingHorizontal: spacing.md, gap: spacing.sm}]}>
          {onBack != null && (
            <Pressable
              accessibilityRole="button"
              accessibilityLabel={title != null ? `Voltar de ${title}` : 'Voltar'}
              onPress={onBack}
              hitSlop={{top: 12, bottom: 12, left: 12, right: 12}}
              style={({pressed}) => [styles.backButton, {opacity: pressed ? 0.6 : 1}]}>
              <Icon name="chevron-left" size={22} color={palette.text} label={null} />
            </Pressable>
          )}
          {title != null && (
            <Text
              style={[typography.title, {color: palette.text, flex: 1}]}
              numberOfLines={1}
              accessible={true}
              accessibilityRole="header">
              {title}
            </Text>
          )}
          {title == null && <View style={styles.flex1} />}
          {headerTrailing}
        </View>
      )}
      {scroll ? (
        <ScrollView
          contentContainerStyle={[
            styles.scrollContent,
            {paddingBottom: insets.bottom + spacing.xl},
          ]}
          keyboardShouldPersistTaps="handled"
          {...scrollViewProps}>
          {children}
        </ScrollView>
      ) : (
        <View style={styles.flex1}>{children}</View>
      )}
      {footer != null && (
        <View style={[styles.footer, {paddingBottom: insets.bottom + spacing.sm}]}>
          {footer}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  root: {
    flex: 1,
  },
  header: {
    flexDirection: 'row',
    alignItems: 'center',
  },
  backButton: {
    width: 40,
    height: 40,
    alignItems: 'center',
    justifyContent: 'center',
    borderRadius: 20,
    marginRight: 4,
  },
  flex1: {
    flex: 1,
  },
  scrollContent: {
    paddingHorizontal: 16,
    paddingTop: 4,
  },
  footer: {
    paddingHorizontal: 16,
    paddingTop: 8,
    backgroundColor: 'transparent',
  },
});
