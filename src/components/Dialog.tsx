/**
 * Diálogo minimalista em RN puro: overlay escuro + cartão central com
 * título, corpo e ações. Substitui os dialogs do Material no shell.
 */
import React from 'react';
import {Modal, Pressable, StyleSheet, Text, View} from 'react-native';
import {useTheme} from '../hooks/useTheme';
import {radius, spacing} from '../theme/tokens';

export interface MdgDialogProps {
  visible: boolean;
  title?: string;
  body?: string;
  children?: React.ReactNode;
  actions?: Array<{
    title: string;
    onPress: () => void;
    variant?: 'text' | 'filled' | 'danger';
  }>;
  onDismiss?: () => void;
}

export function MdgDialog({
  visible,
  title,
  body,
  children,
  actions,
  onDismiss,
}: MdgDialogProps): React.JSX.Element {
  const {palette, typography} = useTheme();
  return (
    <Modal visible={visible} transparent={true} animationType="fade" onRequestClose={onDismiss}>
      <View style={styles.overlay}>
        <Pressable style={StyleSheet.absoluteFill} onPress={onDismiss} accessibilityLabel="Fechar" />
        <View
          style={[
            styles.card,
            {
              backgroundColor: palette.surface,
              borderRadius: radius.xl,
            },
          ]}
          accessibilityViewIsModal={true}>
          {title != null && (
            <Text style={[typography.title, {color: palette.text, marginBottom: spacing.sm}]}>
              {title}
            </Text>
          )}
          {body != null && (
            <Text style={[typography.body, {color: palette.textSecondary, marginBottom: spacing.md}]}>
              {body}
            </Text>
          )}
          {children}
          {actions != null && actions.length > 0 && (
            <View style={[styles.actions, {marginTop: children == null ? spacing.sm : spacing.md}]}>
              {actions.map(action => {
                const isFilled = action.variant === 'filled';
                const isDanger = action.variant === 'danger';
                const color = isDanger ? palette.error : isFilled ? palette.onAccent : palette.accent;
                return (
                  <Pressable
                    key={action.title}
                    accessibilityRole="button"
                    onPress={action.onPress}
                    style={({pressed}) => [
                      styles.action,
                      {
                        backgroundColor: isFilled ? palette.accent : 'transparent',
                        borderRadius: radius.md,
                        opacity: pressed ? 0.7 : 1,
                      },
                    ]}>
                    <Text style={[typography.itemTitle, {color}]}>{action.title}</Text>
                  </Pressable>
                );
              })}
            </View>
          )}
        </View>
      </View>
    </Modal>
  );
}

const styles = StyleSheet.create({
  overlay: {
    flex: 1,
    backgroundColor: 'rgba(0, 0, 0, 0.55)',
    alignItems: 'center',
    justifyContent: 'center',
    padding: 24,
  },
  card: {
    width: '100%',
    maxWidth: 420,
    padding: 24,
  },
  actions: {
    flexDirection: 'row',
    justifyContent: 'flex-end',
    flexWrap: 'wrap',
    gap: 8,
  },
  action: {
    paddingHorizontal: 16,
    minHeight: 44,
    alignItems: 'center',
    justifyContent: 'center',
  },
});
