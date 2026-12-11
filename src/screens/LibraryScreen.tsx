/**
 * Biblioteca: busca, filtro de favoritos, recentes, grupos por pasta,
 * capas/ícones e entradas de instalação/conversão. Espelha LibraryScreen.kt
 * (grade adaptativa + wide) consumindo o snapshot da ponte nativa.
 */
import React, {useMemo, useState} from 'react';
import {
  Pressable,
  StyleSheet,
  Text,
  View,
  useWindowDimensions,
} from 'react-native';
import {Button} from '../components/Button';
import {Card} from '../components/Card';
import {CoverImage} from '../components/CoverImage';
import {EmptyState, LoadingState} from '../components/Feedback';
import {Icon} from '../components/Icon';
import {ListItem} from '../components/ListItem';
import {SearchBar, SectionHeader} from '../components/Controls';
import {Screen} from '../components/Screen';
import {useTheme} from '../hooks/useTheme';
import {t} from '../hooks/useStrings';
import {useNavigation} from '../navigation/navigation';
import {MdgBridge} from '../native/MdgBridge';
import {useSnapshotOrDefault} from '../store/useMdgStore';
import type {GameEntry} from '../types/mdg';
import {compareGroupNames, filterGames, formatBytes} from '../utils/format';

export function LibraryScreen(): React.JSX.Element {
  const snapshot = useSnapshotOrDefault();
  const {palette, spacing} = useTheme();
  const {push} = useNavigation();
  const {width} = useWindowDimensions();
  const [query, setQuery] = useState('');
  const [favoritesOnly, setFavoritesOnly] = useState(false);

  const library = snapshot.library;
  const favorites = snapshot.settings.favorites;
  const recentGames = snapshot.settings.recentGames;

  const games = useMemo(() => {
    if (library.kind !== 'ready') {
      return [];
    }
    const base = favoritesOnly
      ? library.games.filter(game => favorites.includes(game.key))
      : library.games;
    return filterGames(base, query);
  }, [library, favoritesOnly, favorites, query]);

  const groups = useMemo(() => {
    const map = new Map<string, GameEntry[]>();
    for (const game of games) {
      const list = map.get(game.groupKey) ?? [];
      list.push(game);
      map.set(game.groupKey, list);
    }
    return new Map(
      [...map.entries()].sort(([a], [b]) => compareGroupNames(a, b)),
    );
  }, [games]);

  const columns = width >= 840 ? 4 : width >= 600 ? 3 : 2;

  const openGame = (game: GameEntry): void => {
    void MdgBridge.selectGame(game.key);
    push({name: 'details'});
  };

  const recent = useMemo(() => {
    if (library.kind !== 'ready' || query.length > 0 || favoritesOnly) {
      return [];
    }
    return recentGames
      .map(key => library.games.find(game => game.key === key))
      .filter((game): game is GameEntry => game != null)
      .slice(0, 3);
  }, [library, recentGames, query, favoritesOnly]);

  let content: React.ReactNode;
  if (library.kind === 'idle' || library.kind === 'loading') {
    content = (
      <LoadingState message={t('library_scanning')} />
    );
  } else if (library.kind === 'error') {
    content = (
      <View style={{paddingTop: spacing.xl, gap: spacing.md}}>
        <EmptyState
          icon="alert-circle"
          title={t('library_error_title')}
          body={t('library_error_body')}
          action={
            <Button
              title={t('action_rescan')}
              icon="rotate-cw"
              variant="tonal"
              onPress={() => void MdgBridge.refreshLibrary()}
            />
          }
        />
        {library.reason === 'NO_FOLDER' && (
          <Button
            title={t('action_choose_folder')}
            icon="folder-plus"
            onPress={() => void pickFolderFlow()}
          />
        )}
      </View>
    );
  } else if (library.kind === 'empty') {
    content = (
      <View style={{paddingTop: spacing.xl, gap: spacing.md}}>
        <EmptyState
          icon="folder"
          title={t('library_empty_title')}
          body={t('library_empty_body')}
          action={
            <Button
              title={t('action_choose_folder')}
              icon="folder-plus"
              onPress={() => void pickFolderFlow()}
            />
          }
        />
      </View>
    );
  } else {
    const installables = library.kind === 'ready' ? library.installables : [];
    content = (
      <View style={{gap: spacing.md}}>
        {recent.length > 0 && (
          <>
            <SectionHeader title={t('library_recent')} icon="clock" />
            <View style={[styles.recentRow, {gap: spacing.md}]}>
              {recent.map(game => (
                <RecentCard key={game.key} game={game} onPress={() => openGame(game)} />
              ))}
            </View>
          </>
        )}

        <View style={{height: spacing.xs}} />
        <SearchBar
          value={query}
          onChange={setQuery}
          placeholder={t('library_search_hint')}
        />

        <View style={[styles.filterRow, {gap: spacing.sm + 4}]}>
          <FilterChip
            label={t('filter_all')}
            selected={!favoritesOnly}
            onPress={() => setFavoritesOnly(false)}
          />
          <FilterChip
            label={t('filter_favorites')}
            icon="star"
            selected={favoritesOnly}
            onPress={() => setFavoritesOnly(true)}
          />
        </View>

        {games.length === 0 ? (
          <EmptyState
            icon="search"
            title={t('library_no_results_title')}
            body={t('library_no_results_body')}
          />
        ) : (
          [...groups.entries()].map(([groupKey, groupGames]) => (
            <View key={groupKey} style={{gap: spacing.sm + 2}}>
              <View style={[styles.groupHeader, {paddingHorizontal: spacing.xs}]}>
                <Icon name="folder" size={13} color={palette.textTertiary} label={null} />
                <Text style={[styles.groupLabel, {color: palette.textTertiary}]} numberOfLines={1}>
                  {groupKey}
                </Text>
                <Text style={[styles.groupLabel, {color: palette.textTertiary}]}>
                  {String(groupGames.length)}
                </Text>
              </View>
              <View style={styles.grid}>
                {groupGames.map(game => (
                  <GameCard key={game.key} game={game} columns={columns} onPress={() => openGame(game)} favorite={favorites.includes(game.key)} />
                ))}
              </View>
            </View>
          ))
        )}

        {installables.length > 0 && (
          <View style={{gap: spacing.sm + 2, paddingTop: spacing.md}}>
            <SectionHeader title={t('install_section_title')} icon="archive" />
            <Card>
              <View style={{padding: 4}}>
                {installables.map(item => (
                  <ListItem
                    key={item.relativePath}
                    icon={item.kind === 'zip' ? 'archive' : 'disc'}
                    title={item.name}
                    subtitle={`${t(
                      item.kind === 'zip'
                        ? 'install_kind_zip'
                        : item.kind === 'bin_cue'
                          ? 'install_kind_cd'
                          : 'install_kind_iso',
                    )} · ${formatBytes(item.sizeBytes)}`}
                    onPress={() => {
                      void MdgBridge.requestInstall(item.relativePath);
                    }}
                  />
                ))}
              </View>
            </Card>
          </View>
        )}
      </View>
    );
  }

  return (
    <Screen
      title={t('nav_library')}
      headerTrailing={
        <View style={[styles.headerActions, {gap: spacing.sm}]}>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={t('action_rescan')}
            onPress={() => void MdgBridge.refreshLibrary()}
            hitSlop={{top: 12, bottom: 12, left: 8, right: 8}}
            style={({pressed}) => ({opacity: pressed ? 0.6 : 1})}>
            <Icon name="rotate-cw" size={20} color={palette.textSecondary} label={null} />
          </Pressable>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={t('action_choose_folder')}
            onPress={() => void pickFolderFlow()}
            hitSlop={{top: 12, bottom: 12, left: 8, right: 8}}
            style={({pressed}) => ({opacity: pressed ? 0.6 : 1})}>
            <Icon name="folder-plus" size={20} color={palette.textSecondary} label={null} />
          </Pressable>
        </View>
      }>
      {content}
    </Screen>
  );
}

async function pickFolderFlow(): Promise<void> {
  // O fluxo real usa SAF no nativo; o resultado chega via evento folderPicked
  // (tratado no AppViewModel nativo) e o snapshot atualiza a biblioteca.
  await MdgBridge.pickFolder(null);
}

function GameCard({
  game,
  columns,
  onPress,
  favorite,
}: {
  game: GameEntry;
  columns: number;
  onPress: () => void;
  favorite: boolean;
}): React.JSX.Element {
  const {palette, spacing, radius, typography} = useTheme();
  const coverWidth = columns >= 3 ? 148 : 148;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={game.name}
      onPress={onPress}
      style={({pressed}) => [
        styles.gameCard,
        {
          borderRadius: radius.md,
          opacity: pressed ? 0.88 : 1,
          flexBasis: `${100 / columns}%` as `${number}%`,
        },
      ]}>
      <View style={{position: 'relative'}}>
        <CoverImage game={game} width={coverWidth} />
        {favorite && (
          <View
            style={[
              styles.favoriteBadge,
              {borderRadius: radius.full, backgroundColor: palette.surface},
            ]}>
            <Icon name="star" size={13} color={palette.accent} label={null} />
          </View>
        )}
      </View>
      <Text
        style={[typography.itemTitle, {color: palette.text, marginTop: spacing.sm - 2}]}
        numberOfLines={2}>
        {game.name}
      </Text>
      <Text style={[typography.bodySmall, {color: palette.textTertiary}]} numberOfLines={1}>
        {game.folderLabel}
      </Text>
    </Pressable>
  );
}

function RecentCard({
  game,
  onPress,
}: {
  game: GameEntry;
  onPress: () => void;
}): React.JSX.Element {
  const {palette, radius, typography} = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={game.name}
      onPress={onPress}
      style={({pressed}) => [
        styles.recentCard,
        {borderRadius: radius.md, opacity: pressed ? 0.88 : 1},
      ]}>
      <CoverImage game={game} width={46} height={46} iconOnly={true} />
      <View style={{flex: 1}}>
        <Text style={[typography.itemTitle, {color: palette.text}]} numberOfLines={1}>
          {game.name}
        </Text>
        <Text style={[typography.bodySmall, {color: palette.textTertiary}]} numberOfLines={1}>
          {game.relativeExe}
        </Text>
      </View>
      <Icon name="play" size={16} color={palette.accent} label={null} />
    </Pressable>
  );
}

function FilterChip({
  label,
  icon,
  selected,
  onPress,
}: {
  label: string;
  icon?: 'star';
  selected: boolean;
  onPress: () => void;
}): React.JSX.Element {
  const {palette, radius, spacing, typography} = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{selected}}
      accessibilityLabel={label}
      onPress={onPress}
      style={({pressed}) => [
        styles.chip,
        {
          borderRadius: radius.full,
          backgroundColor: selected ? palette.accentSoft : 'transparent',
          borderColor: selected ? 'transparent' : palette.border,
          paddingHorizontal: spacing.md,
          opacity: pressed ? 0.7 : 1,
        },
      ]}>
      {icon != null && <Icon name={icon} size={13} color={selected ? palette.accent : palette.textTertiary} label={null} />}
      <Text
        style={[
          typography.bodySmall,
          {color: selected ? palette.accent : palette.textSecondary, fontWeight: selected ? '600' : '400'},
        ]}>
        {label}
      </Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  headerActions: {
    flexDirection: 'row',
    alignItems: 'center',
  },
  recentRow: {
    flexDirection: 'row',
    flexWrap: 'wrap',
  },
  recentCard: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: 10,
    padding: 10,
    backgroundColor: 'transparent',
    flex: 1,
    minWidth: 220,
  },
  filterRow: {
    flexDirection: 'row',
    flexWrap: 'wrap',
  },
  chip: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: 6,
    minHeight: 34,
    borderWidth: 1,
  },
  groupHeader: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: 6,
    paddingTop: 8,
  },
  groupLabel: {
    fontSize: 12,
    fontWeight: '500',
    letterSpacing: 0.5,
    flexShrink: 1,
  },
  grid: {
    flexDirection: 'row',
    flexWrap: 'wrap',
  },
  gameCard: {
    alignItems: 'flex-start',
    padding: 6,
    minWidth: 140,
    maxWidth: '50%',
    minHeight: 48,
  },
  favoriteBadge: {
    position: 'absolute',
    top: 6,
    right: 6,
    width: 26,
    height: 26,
    alignItems: 'center',
    justifyContent: 'center',
  },
});
