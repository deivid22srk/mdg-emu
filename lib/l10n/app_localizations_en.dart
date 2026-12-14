// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'app_localizations.dart';

// ignore_for_file: type=lint

/// The translations for English (`en`).
class AppLocEn extends AppLoc {
  AppLocEn([String locale = 'en']) : super(locale);

  @override
  String get appTagline => 'A Direct3D 8 emulator for Android';

  @override
  String get navLibrary => 'Library';

  @override
  String get navSettings => 'Settings';

  @override
  String get actionBack => 'Back';

  @override
  String get actionCancel => 'Cancel';

  @override
  String get actionChangeFolder => 'Change folder';

  @override
  String get actionChooseFolder => 'Choose folder';

  @override
  String get actionClear => 'Clear';

  @override
  String get actionClose => 'Close';

  @override
  String get actionContinue => 'Continue';

  @override
  String get actionDelete => 'Delete';

  @override
  String get actionDiscard => 'Discard';

  @override
  String get actionDone => 'Done';

  @override
  String get actionMore => 'More actions';

  @override
  String get actionQuitGame => 'Exit';

  @override
  String get actionRescan => 'Rescan';

  @override
  String get actionReset => 'Reset';

  @override
  String get actionResume => 'Resume';

  @override
  String get actionRetry => 'Try again';

  @override
  String get actionSave => 'Save';

  @override
  String get actionSkip => 'Skip';

  @override
  String get actionTest => 'Test';

  @override
  String get onboardingWelcomeTitle => 'Your game, your pace';

  @override
  String get onboardingWelcomeBody =>
      'A library designed for the phone, with settings that actually reach the emulation core.';

  @override
  String onboardingPageIndicator(int n, int total) {
    return 'Page $n of $total';
  }

  @override
  String get onboardingFeatureLibrary => 'A real library';

  @override
  String get onboardingFeatureLibraryBody =>
      'Scans the folder you choose, finds the .exe files and uses local covers when they exist.';

  @override
  String get onboardingFeatureReal => 'No placebo settings';

  @override
  String get onboardingFeatureRealBody =>
      'Only what the core supports is shown; what doesn\'t exist yet is said plainly.';

  @override
  String get onboardingFolderTitle => 'Where are your games?';

  @override
  String get onboardingFolderBody =>
      'Choose the folder that contains the game\'s .exe and its data files. Access goes through Android\'s folder picker.';

  @override
  String get onboardingFolderSelectedLabel => 'Folder chosen';

  @override
  String get onboardingNoFolder => 'No folder chosen yet';

  @override
  String get onboardingFolderHint =>
      'The permission is durable: the app keeps reading the folder after a restart.';

  @override
  String get onboardingPermissionAllFiles =>
      'To play, the app needs access to all files — it asks for it when you pick the folder.';

  @override
  String get onboardingThemeTitle => 'Your way';

  @override
  String get onboardingThemeBody =>
      'Pick a theme now; you can change it any time in settings.';

  @override
  String get onboardingFinish => 'Start using';

  @override
  String get libraryTitle => 'My games';

  @override
  String get librarySubtitle => 'Tap a game to see the details.';

  @override
  String get libraryScanning => 'Looking for games…';

  @override
  String get libraryScanningHint =>
      'Scanning the chosen folder in the background.';

  @override
  String get librarySearchHint => 'Search games';

  @override
  String get libraryRecent => 'Recently played';

  @override
  String get libraryEmptyTitle => 'Your library is empty';

  @override
  String get libraryEmptyBody =>
      'Choose the folder that contains the game\'s .exe to start.';

  @override
  String libraryEmptyFolder(String folder) {
    return 'No .exe found in $folder.';
  }

  @override
  String get libraryNoResultsTitle => 'Nothing found';

  @override
  String get libraryNoResultsBody =>
      'Try another name, clear the filters or rescan the folder.';

  @override
  String get libraryErrorTitle => 'Could not read the folder';

  @override
  String get libraryErrorBody =>
      'The permission may have been revoked. Choose the folder again.';

  @override
  String get libraryAddFolder => 'Add folder';

  @override
  String get filterAll => 'All';

  @override
  String get filterFavorites => 'Favorites';

  @override
  String get sortName => 'Name';

  @override
  String get sortRecent => 'Recent';

  @override
  String libraryCount(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n games',
      one: '$n game',
    );
    return '$_temp0';
  }

  @override
  String get installSectionTitle => 'To install';

  @override
  String get installButton => 'Install';

  @override
  String get installKindZip => 'ZIP file';

  @override
  String get installKindCd => 'CD image (BIN/CUE)';

  @override
  String get installKindIso => 'ISO image';

  @override
  String installCalculatingTitle(String name) {
    return 'Preparing $name…';
  }

  @override
  String get installCalculating =>
      'Calculating the game size and required space…';

  @override
  String installConfirmTitle(String name) {
    return 'Install $name?';
  }

  @override
  String installConfirmBody(
    String name,
    String needs,
    String free,
    String folder,
  ) {
    return 'It will extract $name into the games folder (folder “$folder”). You need $needs free on the device (you have $free).';
  }

  @override
  String get installKeepSource => 'Keep the original file';

  @override
  String installProgressTitle(String name) {
    return 'Installing $name';
  }

  @override
  String get installPhaseZip => 'Extracting the ZIP file…';

  @override
  String get installPhaseCd => 'Extracting the CD image…';

  @override
  String get installPhaseCab => 'Extracting the game files…';

  @override
  String get installPhaseFinishing => 'Finishing…';

  @override
  String installProgressBytes(String done, String total) {
    return '$done of $total';
  }

  @override
  String get installProgressFiles => 'files';

  @override
  String installDone(String name) {
    return '$name installed';
  }

  @override
  String get installFailedTitle => 'The installation failed';

  @override
  String get convertTitle => 'Convert to ISO';

  @override
  String get convertButton => 'Convert to ISO';

  @override
  String convertSourceDetected(String source) {
    return 'Detected: $source';
  }

  @override
  String get convertNameLabel => 'Game name';

  @override
  String get convertNameHint =>
      'The name goes inside the ISO and shows up in the library.';

  @override
  String get convertCoverLabel => 'Cover';

  @override
  String get convertCoverChoose => 'Choose cover';

  @override
  String get convertCoverRemove => 'Remove cover';

  @override
  String get convertCoverResizing => 'Preparing the cover…';

  @override
  String get convertCoverHint =>
      'The cover goes inside the ISO and shows up in the library even after the app data is cleared.';

  @override
  String get convertOutputLabel => 'Output file';

  @override
  String convertRunningTitle(String name) {
    return 'Converting $name';
  }

  @override
  String get convertPhaseReading => 'Reading the CD image…';

  @override
  String get convertPhaseWriting => 'Writing the ISO…';

  @override
  String convertDone(String name) {
    return '$name converted';
  }

  @override
  String get convertFailedTitle => 'The conversion failed';

  @override
  String get convertBackToLibrary => 'Back to the library';

  @override
  String get convertCancelConfirmTitle => 'Cancel the conversion?';

  @override
  String get convertCancelConfirmBody =>
      'The partial file will be deleted and the conversion has to start over.';

  @override
  String get convertCancelAction => 'Cancel conversion';

  @override
  String get convertDiscardConfirmTitle => 'Discard changes?';

  @override
  String get convertDiscardConfirmBody =>
      'The chosen name and cover will be lost.';

  @override
  String get detailsTitle => 'Details';

  @override
  String get detailsNoGameBody =>
      'No game selected. Go back to the library and tap a game.';

  @override
  String get detailsSubtitle => 'Game information and settings';

  @override
  String get detailsQuickSettings => 'Effective settings';

  @override
  String get detailsPerGame => 'Per-game settings';

  @override
  String get detailsAboutGame => 'About the game';

  @override
  String get detailsFile => 'File';

  @override
  String get detailsFolder => 'Folder';

  @override
  String get detailsFolderSummary => 'Manage folders';

  @override
  String get detailsApplyHint =>
      'CPU and resolution apply on the next launch. The loop limit can change at runtime.';

  @override
  String get gamePlay => 'Play';

  @override
  String get gameFavorite => 'Favorite';

  @override
  String get gameUnfavorite => 'Remove from favorites';

  @override
  String get gameSettings => 'Game settings';

  @override
  String get gameFolder => 'Game folder';

  @override
  String get gameSaveStates => 'Save states';

  @override
  String get gameGlobal => 'Global default';

  @override
  String get gameOverrideActive => 'Override active';

  @override
  String get drawerOpenMenu => 'Open game menu';

  @override
  String get drawerCategoryGame => 'Game';

  @override
  String get drawerRestartGame => 'Restart';

  @override
  String get drawerCategoryPerformance => 'Performance';

  @override
  String get drawerCategoryControls => 'Controls';

  @override
  String get drawerCategoryVideo => 'Video';

  @override
  String get drawerCategorySystem => 'System';

  @override
  String get drawerControlMode => 'Control mode';

  @override
  String get drawerControlGamepad => 'Gamepad';

  @override
  String get drawerControlKeyboard => 'Keyboard';

  @override
  String get drawerControlKeyboardAsGamepad => 'Keyboard→Pad';

  @override
  String get drawerControlTouchMouse => 'Mouse';

  @override
  String get touchMouseSectionSummary =>
      'Touch mouse: moving a finger moves the cursor; a short tap clicks, two fingers right-click, double-tap and hold drags, two-finger drag scrolls.';

  @override
  String get touchMouseModeTrackpad => 'Trackpad';

  @override
  String get touchMouseModeAbsolute => 'Absolute';

  @override
  String get touchMouseSensitivity => 'Sensitivity';

  @override
  String get touchMouseAcceleration => 'Acceleration';

  @override
  String get touchMouseAccelerationOff => 'Off';

  @override
  String get touchMouseButtons => 'On-screen buttons';

  @override
  String get touchMouseButtonsSummary =>
      'Left/right buttons in the bottom corners to hold (drag with a button, menus that need a released button).';

  @override
  String get touchMouseDrawerNote =>
      'The gamepad overlay disappears in this mode — the whole screen is the mouse surface. The physical gamepad keeps working.';

  @override
  String get touchMouseLeftButton => 'L';

  @override
  String get touchMouseRightButton => 'R';

  @override
  String get drawerKeyboardAsGamepadNote =>
      'The keyboard keys work as gamepad buttons (for games that only read a gamepad): WASD = left stick, arrows = D-pad, I/J/K/L = Y/X/A/B, Q/E = LB/RB, ENTER = Start, ESC = Select. The stick is digital (a key is all or nothing).';

  @override
  String get drawerControlModeSummary =>
      'Live: the overlay switches without restarting the game.';

  @override
  String get drawerStickKeys => 'Left stick';

  @override
  String get drawerStickKeysSummary =>
      'When mapped, the left stick fires keys instead of sending the axis. Diagonals press two keys.';

  @override
  String get drawerStickOff => 'Off';

  @override
  String get drawerStickWasd => 'WASD';

  @override
  String get drawerStickArrows => 'Arrows';

  @override
  String get drawerKeyboardNote =>
      'Keys go to the game\'s DirectInput keyboard — they work in games that read the keyboard (WASD, arrows, shortcuts).';

  @override
  String get drawerVideoResolutionNote =>
      'The resolution lives in Performance.';

  @override
  String get drawerMoveLabel => 'Move';

  @override
  String get drawerMoveUp => 'Move up';

  @override
  String get drawerMoveDown => 'Move down';

  @override
  String get drawerMoveLeft => 'Move left';

  @override
  String get drawerMoveRight => 'Move right';

  @override
  String drawerPosition(int h, int v) {
    return 'Position: $h% horizontal, $v% vertical';
  }

  @override
  String get controlEditorAdd => 'Add control';

  @override
  String get controlEditorHint =>
      'Drag to move (snaps to the grid); tap a control to edit.';

  @override
  String get controlEditorGridShow => 'Show grid';

  @override
  String get controlEditorGridHide => 'Hide grid';

  @override
  String get controlEditorResetTitle => 'Reset to default?';

  @override
  String get controlEditorResetText =>
      'This profile\'s controls go back to the default.';

  @override
  String get controlTypeButton => 'Button';

  @override
  String get controlTypeStick => 'Stick';

  @override
  String get controlTypeDpad => 'D-pad';

  @override
  String get controlElementAppearance => 'Appearance';

  @override
  String get controlElementType => 'Type';

  @override
  String get controlElementTypeLocked =>
      'The type does not change after creation.';

  @override
  String get controlElementShape => 'Shape';

  @override
  String get controlShapeCircle => 'Circle';

  @override
  String get controlShapeRoundRect => 'Rounded rectangle';

  @override
  String get controlElementScale => 'Scale';

  @override
  String controlElementScaleValue(int v) {
    return 'Scale: $v%';
  }

  @override
  String get controlElementOpacity => 'Opacity';

  @override
  String controlElementOpacityValue(int v) {
    return 'Opacity: $v%';
  }

  @override
  String get controlElementBehavior => 'Behavior';

  @override
  String get controlElementLabel => 'Label';

  @override
  String get controlElementToggle => 'Toggle';

  @override
  String get controlElementToggleSummary =>
      'On: tapping alternates the state. Off: the button only counts while held.';

  @override
  String get controlElementVisible => 'Visible';

  @override
  String get controlElementVisibleSummary =>
      'Off: the control disappears from the overlay.';

  @override
  String get controlElementPosition => 'Position';

  @override
  String get controlElementBindings => 'Bindings';

  @override
  String get controlElementNoBindings =>
      'No bindings — capture a key or a gamepad button.';

  @override
  String get controlElementCapture => 'Capture binding';

  @override
  String get controlElementListening => 'Press a key or a gamepad button…';

  @override
  String get controlElementBindingUnknown => 'Unrecognized key — try another.';

  @override
  String get controlElementBindingKeyboard => 'Keyboard';

  @override
  String get controlElementBindingGamepad => 'Gamepad';

  @override
  String controlElementBindingClear(String label) {
    return 'Remove binding $label';
  }

  @override
  String get controlElementDelete => 'Delete control';

  @override
  String get controlElementDeleteTitle => 'Delete this control?';

  @override
  String controlElementDeleteText(String label) {
    return 'The control $label will be removed from the profile.';
  }

  @override
  String get controlElementDiscardTitle => 'Discard changes?';

  @override
  String get controlElementDiscardText => 'Unsaved changes will be lost.';

  @override
  String get controlElementHidden => 'Hidden';

  @override
  String get settingsTitle => 'Settings';

  @override
  String get settingsSubtitle => 'Global app and core settings';

  @override
  String get settingsAppearance => 'Appearance';

  @override
  String get settingsAppearanceSummary => 'Theme and language.';

  @override
  String get settingsTheme => 'Theme';

  @override
  String get settingsThemeSystem => 'System';

  @override
  String get settingsThemeLight => 'Light';

  @override
  String get settingsThemeDark => 'Dark';

  @override
  String get settingsThemeAmoled => 'AMOLED';

  @override
  String get settingsPerformance => 'Performance';

  @override
  String get settingsPerformanceSummary => 'CPU mode and loop limit.';

  @override
  String get settingsCpuMode => 'CPU mode';

  @override
  String get settingsCpuSummary => 'x86→AArch64 JIT recompiler or interpreter.';

  @override
  String get settingsCpuSummaryShort => 'Recompiler or interpreter.';

  @override
  String get settingsCpuJit => 'JIT recompiler';

  @override
  String get settingsCpuInterp => 'Interpreter';

  @override
  String get settingsCpuNotMeasured =>
      'The effective mode shows after the first game launch.';

  @override
  String settingsCpuEffective(String mode) {
    return 'On the last launch the core accepted: $mode.';
  }

  @override
  String get settingsCpuJitUnsupported =>
      'This device does not allow executing generated memory; the JIT falls back to the interpreter automatically.';

  @override
  String get settingsCpuLiveHint =>
      'Changing it with the game open applies to the next launch; the effective mode shows on the overlay.';

  @override
  String get settingsFpsLimit => 'Loop limit';

  @override
  String get settingsFpsSummary =>
      'Controls the emulation loop rate. Not video FPS: the Android presentation does not exist yet.';

  @override
  String get settingsFpsSummaryShort => 'Emulation loop rate.';

  @override
  String get settingsFpsNote =>
      '0 = no limit. The core reads the value back and applies it in the loop.';

  @override
  String get settingsFpsUnlimited => 'Unlimited';

  @override
  String settingsFpsValue(int n) {
    return '$n fps';
  }

  @override
  String get settingsVideo => 'Video';

  @override
  String get settingsVideoSummary => 'Internal Direct3D 8 resolution.';

  @override
  String get settingsResolution => 'Internal resolution';

  @override
  String get settingsResolutionSummary => 'Backbuffer handed to Direct3D 8.';

  @override
  String get settingsResolutionSummaryShort => 'D3D8 internal backbuffer.';

  @override
  String get settingsResolutionNative => 'Native';

  @override
  String get settingsResolutionNote =>
      'Applies on restart. “Native” uses the real surface size.';

  @override
  String get settingsDriver => 'Vulkan driver (Turnip)';

  @override
  String get settingsDriverSummary =>
      'Custom Mesa Turnip driver, in the AdrenoTools package format (.zip).';

  @override
  String get settingsDriverSystem => 'System driver';

  @override
  String get settingsDriverChoose => 'Choose driver (.zip)';

  @override
  String get settingsDriverRemove => 'Remove';

  @override
  String get settingsDriverNote =>
      'The driver is extracted to the app storage and applies on the next game launch. If loading fails, the game goes back to the system driver and the reason appears in the Log.';

  @override
  String get settingsDriverMissing =>
      'The selected driver file was not found (deleted?). Pick the package again.';

  @override
  String settingsDriverError(String error) {
    return 'Failed to install the driver: $error';
  }

  @override
  String get settingsControls => 'Controls';

  @override
  String get settingsControlsEnabled => 'On-screen controls';

  @override
  String get settingsControlsEnabledSummary =>
      'Shows the D-pad and buttons during the game.';

  @override
  String get settingsTouchOpacity => 'Controls opacity';

  @override
  String get settingsTouchScale => 'Controls size';

  @override
  String get settingsLeftHanded => 'Left-handed layout';

  @override
  String get settingsLeftHandedSummary =>
      'Swaps the D-pad and face buttons to the other side.';

  @override
  String get settingsHaptics => 'Vibrate on touch';

  @override
  String get settingsHapticsSummary =>
      'Tactile feedback on the touch controls.';

  @override
  String get settingsAnalogSticks => 'Analog sticks';

  @override
  String get settingsAnalogSticksSummary =>
      'Shows both virtual sticks during the game.';

  @override
  String get settingsGamepad => 'Physical gamepad';

  @override
  String get settingsShowFps => 'Show FPS and stats';

  @override
  String get settingsShowFpsSummary =>
      'Chip with FPS, instructions and CPU mode during the game.';

  @override
  String get settingsSystem => 'System';

  @override
  String get settingsSystemSummary => 'Folder, language and about.';

  @override
  String get settingsLanguage => 'App language';

  @override
  String get settingsLanguageSummary =>
      'This app\'s language only (Android 13+).';

  @override
  String get settingsLanguageSystem => 'System';

  @override
  String get settingsAdvanced => 'Advanced';

  @override
  String get settingsAdvancedSummary =>
      'Restore defaults, logs and diagnostics.';

  @override
  String get settingsApplyRestartHint =>
      'CPU and resolution apply when the game starts again.';

  @override
  String get settingsRestoreDefaults => 'Restore preferences';

  @override
  String get settingsRestoreSummary =>
      'Resets theme, CPU, video, controls and overrides to defaults. Keeps folder, favorites and recents.';

  @override
  String get settingsRestoreConfirmTitle => 'Restore defaults?';

  @override
  String get settingsRestoreConfirmBody =>
      'Behavior preferences go back to the default. The folder, favorites and recent games are preserved.';

  @override
  String get gameSettingsTitle => 'Game settings';

  @override
  String get gameSettingsSubtitle => 'Overrides the global for this game only.';

  @override
  String get gameSettingsGlobal => 'Global';

  @override
  String get gameSettingsOverrideTouch => 'This game\'s scale';

  @override
  String get gameSettingsOverrideTouchSummary =>
      'When off, uses the global scale.';

  @override
  String gameSettingsEffective(String cpu, String fps, String resolution) {
    return 'Effective: CPU $cpu · $fps · $resolution';
  }

  @override
  String get gameSettingsReset => 'Use global only';

  @override
  String get gameSettingsResetConfirmTitle => 'Reset this game\'s settings?';

  @override
  String get gameSettingsResetConfirmBody =>
      'This game\'s settings go back to following the global. Global settings do not change.';

  @override
  String get gameSettingsAutosave => 'Saved automatically.';

  @override
  String get gameSettingsCmdline => 'Command line';

  @override
  String get gameSettingsCmdlineSummary =>
      'Arguments passed to the game at launch. E.g.: Antz Extreme Racing needs -C2. Empty = none.';

  @override
  String get gameSettingsCmdlineLabel => 'Arguments';

  @override
  String get gameSettingsCmdlineHint => '-C2';

  @override
  String get gameSettingsExecutable => 'Executable';

  @override
  String get gameSettingsExecutableSummary =>
      'Which .exe of this game runs. The folder has more than one executable — the default is the main one; tap to change.';

  @override
  String get foldersTitle => 'Folders';

  @override
  String get foldersSubtitle =>
      'The library reads the chosen folder via SAF, without broad permissions.';

  @override
  String get foldersCurrent => 'Current folder';

  @override
  String get foldersNone => 'No folder chosen';

  @override
  String get foldersUnknown => 'unknown folder';

  @override
  String get foldersRoot => 'root';

  @override
  String get foldersRecent => 'Recent folders';

  @override
  String get foldersInUse => 'In use';

  @override
  String get foldersUse => 'Use';

  @override
  String get foldersHowto => 'How it works';

  @override
  String get foldersHowtoBody =>
      'Android\'s folder picker hands over a document tree. The app stores the URI and the permission; nothing is copied or sent out of the device.';

  @override
  String get foldersPermissionNote =>
      'If the system revokes the permission, choose the folder again.';

  @override
  String get foldersPermissionTitle => 'Folder access lost';

  @override
  String get foldersPermissionBody =>
      'Android revoked the folder permission. Choose it again to rescan the library.';

  @override
  String get foldersGrantAccess => 'Grant file access';

  @override
  String get controlsTitle => 'Controls';

  @override
  String get controlsSubtitle =>
      'Appearance and mapping of the on-screen controls and the gamepad.';

  @override
  String get controlsPreview => 'Preview';

  @override
  String get controlsLayout => 'Layout and touch';

  @override
  String get controlsGamepadNone => 'No gamepad connected.';

  @override
  String controlsGamepadConnected(String name) {
    return 'Connected: $name';
  }

  @override
  String controlsGamepadId(int id) {
    return 'ID $id';
  }

  @override
  String get controlsGamepadOpen => 'Configure physical gamepad';

  @override
  String get controlsGamepadOpenSummary =>
      'Detection, active device, mapping and input testing.';

  @override
  String get physicalGamepadTitle => 'Physical gamepad';

  @override
  String get physicalGamepadDevices => 'Detected devices';

  @override
  String get physicalGamepadAuto => 'Automatic (first connected)';

  @override
  String get physicalGamepadActive => 'Active';

  @override
  String get physicalGamepadButtons => 'Buttons';

  @override
  String get physicalGamepadAxes => 'Axes';

  @override
  String get physicalGamepadUnbound => 'Unbound';

  @override
  String get physicalGamepadListening => 'Press a button on the device…';

  @override
  String get physicalGamepadListeningAxis => 'Move an axis on the device…';

  @override
  String get physicalGamepadReset => 'Reset to default';

  @override
  String get physicalGamepadTest => 'Input test';

  @override
  String get physicalGamepadTestHint =>
      'Press a button or move an axis to see it here.';

  @override
  String physicalGamepadTestLast(String entry) {
    return 'Last input: $entry';
  }

  @override
  String get physicalGamepadTriggersNote =>
      'Analog triggers (L2/R2) always go to L/R; the stick clicks (L3/R3) have no action in the game.';

  @override
  String get physicalButtonDpadUp => 'D-pad up';

  @override
  String get physicalButtonDpadDown => 'D-pad down';

  @override
  String get physicalButtonDpadLeft => 'D-pad left';

  @override
  String get physicalButtonDpadRight => 'D-pad right';

  @override
  String get physicalButtonA => 'Button A';

  @override
  String get physicalButtonB => 'Button B';

  @override
  String get physicalButtonX => 'Button X';

  @override
  String get physicalButtonY => 'Button Y';

  @override
  String get physicalButtonShoulderL => 'Left shoulder (L1)';

  @override
  String get physicalButtonShoulderR => 'Right shoulder (R1)';

  @override
  String get physicalButtonStart => 'Start';

  @override
  String get physicalButtonSelect => 'Select';

  @override
  String get physicalStickLeft => 'Left stick';

  @override
  String get physicalStickRight => 'Right stick';

  @override
  String physicalStickAxis(String stick, String axis) {
    return '$stick — axis $axis';
  }

  @override
  String get controlsNoteInput =>
      'The preview is interactive and the preferences are real.';

  @override
  String get controlsInputLimitation =>
      'Current limitation: the Android input backend does not forward controls to the guest yet. The JNI receives the events, but the mapping into the game is still in development.';

  @override
  String get profilesTitle => 'Control profiles';

  @override
  String get profilesSubtitle =>
      'One profile per game, like Winlator. Tap a profile to edit the layout.';

  @override
  String profilesForGame(String name) {
    return 'For the game: $name';
  }

  @override
  String get profilesGlobalScope =>
      'No game selected: the choice applies globally.';

  @override
  String get profilesCreate => 'Create profile';

  @override
  String get profilesCreateTitle => 'New profile';

  @override
  String get profilesNameLabel => 'Name';

  @override
  String get profilesNameHint => 'E.g.: Madagascar — platform';

  @override
  String get profilesModeLabel => 'Mode';

  @override
  String get profilesFromLabel => 'Based on';

  @override
  String get profilesFromDefault => 'Default (overlay as-is)';

  @override
  String get profilesEmptyTitle => 'Only the Default profile so far';

  @override
  String get profilesEmptyBody =>
      'Create a profile for this game — or duplicate Default and tweak the layout without losing the original.';

  @override
  String profilesElements(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n elements',
      one: '$n element',
    );
    return '$_temp0';
  }

  @override
  String get profilesActiveGame => 'Active in this game';

  @override
  String get profilesActiveGlobal => 'Active (global)';

  @override
  String get profilesDefaultBadge => 'Default';

  @override
  String get profilesUseForGame => 'Use in this game';

  @override
  String profilesUseGlobalForMode(String mode) {
    return 'Use as global ($mode)';
  }

  @override
  String get profilesClearGame => 'Back to global in this game';

  @override
  String get profilesEdit => 'Edit layout';

  @override
  String get profilesDuplicate => 'Duplicate';

  @override
  String get profilesRename => 'Rename';

  @override
  String get profilesRenameTitle => 'Rename profile';

  @override
  String get profilesDelete => 'Delete';

  @override
  String get profilesDeleteTitle => 'Delete profile?';

  @override
  String profilesDeleteBody(String name) {
    return 'The profile $name will be deleted. If it was active, Default applies again.';
  }

  @override
  String get profilesImport => 'Import';

  @override
  String get profilesExport => 'Export';

  @override
  String get profilesImported => 'Profile imported.';

  @override
  String get profilesImportError => 'Could not read that file as a profile.';

  @override
  String get profilesExported => 'Profile exported.';

  @override
  String get profilesExportError => 'Could not write the file.';

  @override
  String get profilesModeGamepad => 'Gamepad';

  @override
  String get profilesModeKeyboard => 'Keyboard';

  @override
  String get profilesModeKeyboardAsGamepad => 'Keyboard→Pad';

  @override
  String get savesTitle => 'Save states';

  @override
  String get savesUnavailableTitle => 'Not available in this core yet';

  @override
  String get savesUnavailableShort => 'Unavailable';

  @override
  String get savesUnavailableBody =>
      'The emu-state crate is a skeleton and the Machine does not serialize yet. There is no save button that works today.';

  @override
  String get savesWhyTitle => 'Why is there no button?';

  @override
  String get savesWhyBody =>
      'A button that pretends to save is worse than the absence. When the core exposes snapshots, this screen gets the state list and the import/export actions.';

  @override
  String get gamePreparing => 'Preparing the game';

  @override
  String get gamePreparingBody =>
      'Handing the surface to the native core and applying the settings.';

  @override
  String get gamePaused => 'Paused';

  @override
  String get nameEntryOpen => 'Type a name with the keyboard';

  @override
  String get nameEntryTitle => 'Type into the game';

  @override
  String get nameEntryLabel => 'Name';

  @override
  String get nameEntryConfirmEnter => 'Confirm with ENTER at the end';

  @override
  String get nameEntrySend => 'Type';

  @override
  String nameEntryUnsupportedChars(String chars) {
    return 'No matching key — these will not be typed: $chars';
  }

  @override
  String get gameFinishedTitle => 'Game ended';

  @override
  String get gameFinishedBody =>
      'The core returned. Go back to the library whenever you like.';

  @override
  String get gameNativeMissingTitle => 'Native core missing';

  @override
  String get gameNativeMissingBody =>
      'This APK has no libemu.so. Build with the android.yml workflow, which packages the Rust library.';

  @override
  String get overlayStats => 'Stats';

  @override
  String overlayFpsFormat(int n) {
    return 'FPS $n';
  }

  @override
  String overlayDetailFormat(String count, String mode) {
    return 'inst $count · $mode';
  }

  @override
  String get statsModeJit => 'JIT';

  @override
  String get statsModeInterp => 'Interp';

  @override
  String get errorGenericTitle => 'Something went wrong';

  @override
  String get errorStartTitle => 'Failed to start the game';

  @override
  String get errorStartBody =>
      'The core could not load the .exe. Check that the folder contains the game and that the APK has the native library.';

  @override
  String get errorFolderLostTitle => 'Folder inaccessible';

  @override
  String get errorFolderLostBody =>
      'The folder permission was lost. Choose the folder again.';

  @override
  String get aboutTitle => 'About';

  @override
  String get aboutSubtitle => 'Version, core, licenses and logs';

  @override
  String get aboutOpen => 'Open';

  @override
  String get aboutBuild => 'Build';

  @override
  String aboutVersion(String version) {
    return 'Version $version';
  }

  @override
  String get aboutNative => 'Native core';

  @override
  String get aboutNativeMissing => 'Missing in this APK';

  @override
  String get aboutNativeSummary => 'libemu.so (Rust) via JNI';

  @override
  String get aboutAbis => 'Device ABIs';

  @override
  String aboutDevice(String make, String model) {
    return '$make $model';
  }

  @override
  String get aboutAndroid => 'Android';

  @override
  String get aboutCoreCaps => 'What the core does today';

  @override
  String get aboutCoreCapsBody =>
      'JIT/interpreter, internal resolution, instruction counter and loop limit. The Android GPU and input backends are still in development.';

  @override
  String get aboutLimitationsBody =>
      'Limitations: no Android video presentation, no save states, muted audio and guest input not forwarded yet. No fake option is shown as working.';

  @override
  String get aboutLicenses => 'Licenses';

  @override
  String get aboutLicensesBody =>
      'Flutter interface (BSD-3). Kotlin: Apache-2.0. Rust and crates: MIT/Apache-2.0. Instrument Sans: SIL OFL 1.1. The user\'s game is never included or distributed.';

  @override
  String get aboutLogs => 'Session logs';

  @override
  String get aboutLogsSummary => 'Export or copy this session\'s journal.';

  @override
  String get aboutLogsEmpty => 'No events recorded yet.';

  @override
  String get aboutExportLogs => 'Export';

  @override
  String get aboutCopyLogs => 'Copy';

  @override
  String get aboutExportSuccess => 'Log exported.';

  @override
  String get aboutExportError => 'Could not export the log.';

  @override
  String get aboutCopySuccess => 'Log copied.';

  @override
  String get aboutCopyError => 'Could not copy the log.';

  @override
  String get aboutSource => 'Source code';

  @override
  String get aboutSourceBody =>
      'The project is developed in Rust (core), Kotlin (Android bridge and domain) and Flutter/Dart (interface).';

  @override
  String get aboutPrivacyTitle => 'Privacy';

  @override
  String get aboutPrivacyBody =>
      'The game folder is read locally via SAF. The app does not send game files or logs to servers.';

  @override
  String get controlDpadUp => 'D-pad up';

  @override
  String get controlDpadDown => 'D-pad down';

  @override
  String get controlDpadLeft => 'D-pad left';

  @override
  String get controlDpadRight => 'D-pad right';

  @override
  String get controlButtonA => 'Button A';

  @override
  String get controlButtonB => 'Button B';

  @override
  String get controlButtonX => 'Button X';

  @override
  String get controlButtonY => 'Button Y';

  @override
  String get controlShoulderL => 'L trigger';

  @override
  String get controlShoulderR => 'R trigger';

  @override
  String get controlStart => 'Start';

  @override
  String get controlSelect => 'Select';

  @override
  String controlKeyButton(String label) {
    return 'Key $label';
  }

  @override
  String get controlStickLeft => 'Left stick';

  @override
  String get controlStickRight => 'Right stick';

  @override
  String get settingsDiagnostic => 'Core diagnostics';

  @override
  String get settingsDiagnosticSummary =>
      'Reads back the settings the JNI accepted.';

  @override
  String get settingsDiagnosticTitle => 'JNI bridge';

  @override
  String get settingsDiagnosticUnavailable =>
      'libemu.so is not loaded in this APK.';

  @override
  String settingsDiagnosticResult(
    String version,
    int req,
    int eff,
    int w,
    int h,
    int fps,
    String jit,
  ) {
    return 'version: $version\ncpu requested: $req\ncpu effective: $eff\ndisplay: $w x $h\nfps: $fps\nJIT supported: $jit';
  }

  @override
  String settingsDiagnosticError(String error) {
    return 'Failed to read the core: $error';
  }
}
