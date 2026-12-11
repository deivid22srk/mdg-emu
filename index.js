/**
 * MDG Emu — ponto de entrada do React Native.
 * @format
 */

import {AppRegistry} from 'react-native';
import {MdgApp} from './src/app/MdgApp';
import {name as appName} from './app.json';

AppRegistry.registerComponent(appName, () => MdgApp);
