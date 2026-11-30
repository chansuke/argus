import { Stack } from "expo-router";
import { StatusBar } from "expo-status-bar";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { color } from "../src/parts";
import { SessionProvider } from "../src/session";

export default function Layout() {
  return (
    <SafeAreaProvider>
      <StatusBar style="light" />
      <SessionProvider>
        <Stack screenOptions={{ headerShown: false, contentStyle: { backgroundColor: color.ground } }} />
      </SessionProvider>
    </SafeAreaProvider>
  );
}
