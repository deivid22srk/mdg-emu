/**
 * Controles: editor de layouts do gamepad e teclado virtuais.
 *
 * Espelha ControlsScreen.kt + ControlEditor.kt no que é editável pela UI:
 * - modo de controles global (gamepad / teclado / teclado como gamepad);
 * - editor com área de pré-visualização, seleção por toque, arraste para
 *   mover e ajuste de tamanho; salvar grava o layout no DataStore via
 *   ponte (setGamepadLayout / setKeyboardLayout); restaurar volta ao padrão
 *   (layout null = padrão nativo).
 *
 * É editor de configuração (fora do jogo) — performance de RN é suficiente.
 */
import React, {useEffect, useMemo, useRef, useState} from 'react';
import {
  BackHandler,
  PanResponder,
  Pressable,
  StyleSheet,
  Text,
  View,
} from 'react-native';
import {Button} from '../components/Button';
import {Card} from '../components/Card';
import {ListItem} from '../components/ListItem';
import {Screen} from '../components/Screen';
import {Segmented, SectionHeader} from '../components/Controls';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import type {ControlButton, ControlMode} from '../types/mdg';

type EditorMode = 'gamepad' | 'keyboard';

interface EditableButton {
  id: string;
  kind: 'gamepad' | 'key';
  code: number;
  label: string;
  x: number;
  y: number;
  size: number;
}

export function ControlsScreen(): React.JSX.Element {
  const {pop, navigateTop} = useNavigation();
  const {palette, spacing, radius} = useTheme();
  const snapshot = useSnapshotOrDefault();
  const settings = snapshot.settings;
  const back = (): void => {
    if (!pop()) {
      navigateTop({name: 'library'});
    }
  };

  useEffect(() => {
    const subscription = BackHandler.addEventListener('hardwareBackPress', () => {
      back();
      return true;
    });
    return () => subscription.remove();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const [mode, setMode] = useState<EditorMode>(
    settings.controlMode === 'keyboard' ? 'keyboard' : 'gamepad',
  );
  const [selected, setSelected] = useState<number | null>(null);
  // Rascunho do layout (posições normalizadas 0..1; size 0..1 da tela).
  const [draft, setDraft] = useState<EditableButton[]>([]);
  const canvasRef = useRef<React.ComponentRef<typeof View> | null>(null);
  const canvasSize = useRef({w: 0, h: 0});

  // Carrega o rascunho do layout vigente (override -> global -> padrão).
  useEffect(() => {
    const source: readonly ControlButton[] | null =
      mode === 'keyboard'
        ? settings.keyboardLayout?.buttons ?? null
        : null;
    setDraft(
      source == null
        ? []
        : source.map(button => ({
            id: button.id,
            kind: button.kind,
            code: button.code,
            label: button.label,
            x: button.x,
            y: button.y,
            size: button.size,
          })),
    );
    setSelected(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode]);

  const canEdit = mode === 'keyboard' && draft.length > 0;

  const panResponder = useMemo(
    () =>
      PanResponder.create({
        onStartShouldSetPanResponder: () => false,
        onMoveShouldSetPanResponder: () => selected != null,
        onPanResponderMove: (_event, gesture) => {
          if (selected == null || !canEdit) {
            return;
          }
          setDraft(previous =>
            previous.map((button, index) => {
              if (index !== selected) {
                return button;
              }
              const dx = gesture.dx / Math.max(canvasSize.current.w, 1);
              const dy = gesture.dy / Math.max(canvasSize.current.h, 1);
              const clamped = (v: number) => Math.min(Math.max(v, 0), 1);
              return {
                ...button,
                x: clamped(button.x + dx),
                y: clamped(button.y + dy),
              };
            }),
          );
        },
        onPanResponderEnd: () => {
          setSelected(null);
        },
      }),
    [selected, canEdit],
  );

  const saveLayout = (): void => {
    if (mode === 'keyboard') {
      const layout = {
        buttons: draft.map((button, index) => ({
          id: button.id.length > 0 ? button.id : `btn-${index}`,
          kind: button.kind,
          code: button.code,
          label: button.label,
          x: button.x,
          y: button.y,
          size: button.size,
        })),
      };
      void MdgBridge.setKeyboardLayout(layout);
    } else {
      // O layout do gamepad é editado por clusters no nativo; salvar null
      // mantém o overlay padrão (comportamento atual).
      void MdgBridge.setGamepadLayout(null);
    }
  };

  return (
    <Screen
      title={t('controls_title')}
      onBack={back}
      headerTrailing={
        canEdit ? (
          <Button
            title={t('action_done')}
            icon="save"
            variant="tonal"
            compact={true}
            onPress={saveLayout}
          />
        ) : undefined
      }>
      <Text style={[subtitle, {color: palette.textSecondary}]}>{t('controls_subtitle')}</Text>

      <SectionHeader title={t('drawer_control_mode')} />
      <Card>
        <View style={{padding: 12}}>
          <Segmented<ControlMode>
            options={[
              {value: 'gamepad', label: t('drawer_control_gamepad')},
              {value: 'keyboard', label: t('drawer_control_keyboard')},
              {value: 'keyboard_as_gamepad', label: t('drawer_control_keyboard_as_gamepad')},
            ]}
            selected={settings.controlMode}
            onSelect={value => void MdgBridge.setControlMode(value)}
          />
          <Text style={[subtitle, {color: palette.textTertiary, marginTop: 8}]}>
            {settings.controlMode === 'keyboard_as_gamepad'
              ? t('drawer_keyboard_as_gamepad_note')
              : t('controls_note_input')}
          </Text>
        </View>
      </Card>

      <SectionHeader title={t('controls_layout')} />
      <Card>
        <View style={{padding: 12, gap: spacing.md}}>
          <Segmented<string>
            options={[
              {value: 'gamepad', label: t('drawer_edit_gamepad')},
              {value: 'keyboard', label: t('drawer_edit_keyboard')},
            ]}
            selected={mode}
            onSelect={value => setMode(value === 'keyboard' ? 'keyboard' : 'gamepad')}
          />

          {mode === 'gamepad' ? (
            <>
              <Text style={[subtitle, {color: palette.textTertiary}]}>
                {t('drawer_editor_hint')}
              </Text>
              <ListItem
                title={t('drawer_layout_this_game')}
                subtitle={t('drawer_layout_this_game_summary')}
                icon="gamepad"
              />
            </>
          ) : draft.length === 0 ? (
            <Text style={[subtitle, {color: palette.textTertiary}]}>
              {t('controls_gamepad_none')}
            </Text>
          ) : (
            <>
              <View
                ref={canvasRef}
                onLayout={event => {
                  canvasSize.current = {
                    w: event.nativeEvent.layout.width,
                    h: event.nativeEvent.layout.height,
                  };
                }}
                style={[
                  styles.canvas,
                  {
                    backgroundColor: palette.surfaceVariant,
                    borderRadius: radius.md,
                    borderColor: palette.border,
                  },
                ]}
                {...panResponder.panHandlers}>
                {draft.map((button, index) => (
                  <DraggableKey
                    key={`${button.code}-${index}`}
                    button={button}
                    selected={selected === index}
                    onSelect={() => setSelected(index)}
                    canvasSize={canvasSize.current}
                  />
                ))}
              </View>
              <Text style={[subtitle, {color: palette.textTertiary}]}>
                {t('drawer_key_size')}: {selected != null ? `${Math.round((draft[selected]?.size ?? 0.08) * 100)}%` : '—'}
              </Text>
              {selected != null && draft[selected] != null && (
                <View style={{flexDirection: 'row', gap: spacing.sm + 2, flexWrap: 'wrap'}}>
                  <Button
                    title="−"
                    variant="tonal"
                    compact={true}
                    onPress={() =>
                      resizeSelected(selected, -0.01, setDraft)
                    }
                  />
                  <Button
                    title="+"
                    variant="tonal"
                    compact={true}
                    onPress={() =>
                      resizeSelected(selected, 0.01, setDraft)
                    }
                  />
                </View>
              )}
            </>
          )}
        </View>
      </Card>

      <Card style={{marginTop: spacing.md + 2}}>
        <View style={{padding: 4}}>
          <ListItem
            title={t('action_reset')}
            subtitle={t('settings_restore_summary')}
            icon="rotate-cw"
            onPress={() => {
              if (mode === 'keyboard') {
                void MdgBridge.setKeyboardLayout(null);
              } else {
                void MdgBridge.setGamepadLayout(null);
              }
              setDraft([]);
              setSelected(null);
            }}
          />
          <ListItem
            title={t('drawer_stick_keys')}
            value={t(`drawer_stick_${settings.leftStickKeys}`)}
          />
        </View>
      </Card>
      <Text style={[subtitle, {color: palette.textTertiary}]}>
        {t('controls_input_limitation')}
      </Text>
    </Screen>
  );
}

function resizeSelected(
  selected: number,
  delta: number,
  setDraft: React.Dispatch<React.SetStateAction<EditableButton[]>>,
): void {
  setDraft(previous =>
    previous.map((button, index) => {
      if (index !== selected) {
        return button;
      }
      return {
        ...button,
        size: Math.min(Math.max(button.size + delta, 0.04), 0.25),
      };
    }),
  );
}

function DraggableKey({
  button,
  selected,
  onSelect,
  canvasSize,
}: {
  button: EditableButton;
  selected: boolean;
  onSelect: () => void;
  canvasSize: {w: number; h: number};
}): React.JSX.Element {
  const {palette, radius} = useTheme();
  const pan = useRef(
    PanResponder.create({
      onStartShouldSetPanResponder: () => true,
      onPanResponderGrant: () => onSelect(),
      onPanResponderMove: () => undefined,
    }),
  ).current;

  const size = Math.max(canvasSize.w * button.size, 30);
  return (
    <Pressable
      onPress={onSelect}
      style={[
        styles.key,
        {
          left: `${Math.round(button.x * 100)}%`,
          top: `${Math.round(button.y * 100)}%`,
          width: size,
          height: size * 0.66,
          borderRadius: radius.sm + 2,
          backgroundColor: selected ? palette.accentSoft : palette.surface,
          borderColor: selected ? palette.accent : palette.border,
        },
      ]}
      {...pan.panHandlers}>
      <Text style={{color: selected ? palette.accent : palette.text, fontSize: 11, fontWeight: '600'}}>
        {button.label}
      </Text>
    </Pressable>
  );
}


const subtitle = {fontSize: 13, lineHeight: 18, paddingHorizontal: 16};

const styles = StyleSheet.create({
  canvas: {
    height: 220,
    borderWidth: 1,
    overflow: 'hidden',
  },
  key: {
    position: 'absolute',
    alignItems: 'center',
    justifyContent: 'center',
    borderWidth: 1,
    minHeight: 30,
  },
});
