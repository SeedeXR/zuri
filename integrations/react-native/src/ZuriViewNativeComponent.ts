// The native view's spec, for React Native's codegen: its props, its event and its commands.
import type { HostComponent, ViewProps } from 'react-native';
import type { DirectEventHandler, Double, Int32 } from 'react-native/Libraries/Types/CodegenTypes';
import codegenNativeCommands from 'react-native/Libraries/Utilities/codegenNativeCommands';
import codegenNativeComponent from 'react-native/Libraries/Utilities/codegenNativeComponent';

export interface NativeProps extends ViewProps {
  /** The .zur file's bytes, in base64. */
  data?: string;
  artboard?: Int32;
  /** A ZURI_FIT_* value OR a ZURI_ALIGN_* one (shifted by 8). */
  layout?: Int32;
  onZuriEvent?: DirectEventHandler<Readonly<{ name: string }>>;
}

type ComponentType = HostComponent<NativeProps>;

interface NativeCommands {
  fire: (view: React.ElementRef<ComponentType>, name: string) => void;
  setNumber: (view: React.ElementRef<ComponentType>, name: string, value: Double) => void;
  setString: (view: React.ElementRef<ComponentType>, name: string, value: string) => void;
  setColor: (view: React.ElementRef<ComponentType>, name: string, argb: Int32) => void;
  pointer: (view: React.ElementRef<ComponentType>, kind: Int32, x: Double, y: Double) => void;
}

export const Commands: NativeCommands = codegenNativeCommands<NativeCommands>({
  supportedCommands: ['fire', 'setNumber', 'setString', 'setColor', 'pointer'],
});

export default codegenNativeComponent<NativeProps>('ZuriView') as ComponentType;
