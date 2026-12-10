// The example app CI makes (scripts/verify-react-native.sh): the button, tapped by command once it
// shows; what it hears is logged, "ZURI_OK clicked", which the run waits for in the device's log.
// (As an error: a Release build's log drops what is less.)
import React, { useEffect, useRef } from 'react';
import { View } from 'react-native';
import { Zuri, type ZuriHandle } from '@seedexr/zuri-react-native';
import button from './button';

export default function App() {
  const zuri = useRef<ZuriHandle>(null);
  useEffect(() => {
    const tap = setTimeout(() => {
      zuri.current?.pointer('down', 160, 80);
      zuri.current?.pointer('up', 160, 80);
    }, 2000);
    return () => clearTimeout(tap);
  }, []);
  return (
    <View style={{ flex: 1, alignItems: 'center', justifyContent: 'center' }}>
      <Zuri ref={zuri} base64={button} style={{ width: 320, height: 160 }} onEvent={(name) => console.error(`ZURI_OK ${name}`)} />
    </View>
  );
}
