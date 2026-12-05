// The design's look (docs/design/README.md) in React Native.
import { useRef, useState, type ReactNode } from "react";
import { Platform, Pressable, ScrollView, StyleSheet, Text, TextInput, View, type ScrollViewInstance, type TextInputProps } from "react-native";
import { SafeAreaView } from "react-native-safe-area-context";
import { errorText, type ApiError, type Tone } from "@argus/client";
import type { Live } from "@argus/client/react";

export const color = {
  ground: "#0F1114",
  panel: "#171A1F",
  raised: "#1E2228",
  deep: "#0B0D10",
  line: "#262A31",
  edge: "#3A3F48",
  text: "#E6E8EB",
  soft: "#B4BAC3",
  accent: "#F2B544",
  onAccent: "#1A1406",
} as const;

const TONES: Record<Tone, { fg: string; fill: string; line: string }> = {
  bad: { fg: "#F6B58D", fill: "#4A2E1A", line: "#6B4426" },
  note: { fg: "#F2C766", fill: "#3D3214", line: "#5C4A1C" },
  good: { fg: "#9ED8BC", fill: "#1A2E24", line: "#2F5A47" },
  busy: { fg: "#9CC9FF", fill: "#1C2B40", line: "#2A3A52" },
  plain: { fg: color.soft, fill: color.raised, line: color.line },
};

export const mono = Platform.select({ ios: "Menlo", default: "monospace" });

/** `follow`: keep the end in view while the reader is there, as new entries arrive. */
export function Screen(props: { title: string; detail?: string; onBack?: () => void; footer?: ReactNode; follow?: boolean; children: ReactNode }) {
  const scroll = useRef<ScrollViewInstance>(null);
  const atEnd = useRef(true);
  return (
    <SafeAreaView style={styles.screen}>
      <View style={styles.header}>
        {props.onBack !== undefined && (
          <Pressable accessibilityRole="button" onPress={props.onBack} style={styles.back}>
            <Text style={styles.soft}>← Back</Text>
          </Pressable>
        )}
        <Text accessibilityRole="header" style={styles.title}>
          {props.title}
        </Text>
        {props.detail !== undefined && <Text style={styles.soft}>{props.detail}</Text>}
      </View>
      <ScrollView
        ref={scroll}
        style={styles.fill}
        contentContainerStyle={styles.body}
        keyboardShouldPersistTaps="handled"
        scrollEventThrottle={100}
        onScroll={({ nativeEvent: { contentOffset, contentSize, layoutMeasurement } }) => {
          atEnd.current = contentOffset.y + layoutMeasurement.height >= contentSize.height - 120;
        }}
        onContentSizeChange={() => {
          if (props.follow === true && atEnd.current) scroll.current?.scrollToEnd({ animated: false });
        }}
      >
        {props.children}
      </ScrollView>
      {props.footer !== undefined && <View style={styles.footer}>{props.footer}</View>}
    </SafeAreaView>
  );
}

export function Panel({ tone = "plain", children }: { tone?: Tone; children: ReactNode }) {
  return <View style={[styles.panel, { borderColor: TONES[tone].line }]}>{children}</View>;
}

export function Pill({ tone, children }: { tone: Tone; children: string }) {
  return <Text style={[styles.pill, { color: TONES[tone].fg, backgroundColor: TONES[tone].fill }]}>{children}</Text>;
}

export function Body({ strong = false, tone, children }: { strong?: boolean; tone?: Tone; children: ReactNode }) {
  return <Text style={[styles.text, strong && styles.strong, tone !== undefined && { color: TONES[tone].fg }]}>{children}</Text>;
}

export function Note({ children }: { children: ReactNode }) {
  return <Text style={styles.soft}>{children}</Text>;
}

/** Text shown exactly as it is. */
export function Code({ label, children }: { label: string; children: string }) {
  return (
    <Text accessibilityLabel={`${label}: ${children}`} selectable style={styles.code}>
      {children}
    </Text>
  );
}

export function Button(props: { text: string; main?: boolean; disabled?: boolean; onPress: () => void }) {
  const main = props.main === true;
  return (
    <Pressable
      accessibilityRole="button"
      disabled={props.disabled === true}
      onPress={props.onPress}
      style={({ pressed }) => [styles.button, main && styles.main, (pressed || props.disabled === true) && styles.dim]}
    >
      <Text style={[styles.buttonText, main && { color: color.onAccent }]}>{props.text}</Text>
    </Pressable>
  );
}

export function Field({ label, ...input }: TextInputProps & { label: string }) {
  const [focused, setFocused] = useState(false);
  return (
    <View style={styles.gap}>
      <Text style={styles.soft}>{label}</Text>
      <TextInput
        accessibilityLabel={label}
        placeholderTextColor="#9AA1AC"
        {...input}
        onFocus={() => {
          setFocused(true);
        }}
        onBlur={() => {
          setFocused(false);
        }}
        style={[styles.input, input.multiline === true && styles.multiline, focused && { borderColor: color.accent }]}
      />
    </View>
  );
}

export function ErrorNote({ error }: { error: ApiError | null }) {
  return error === null ? null : (
    <View accessibilityRole="alert">
      <Body tone="bad">{errorText(error)}</Body>
    </View>
  );
}

/** Shows `children` only once there is a value to show. */
export function Loaded<T>({ live, children }: { live: Live<T>; children: (value: T) => ReactNode }) {
  if (live.kind === "failed") return <ErrorNote error={live.error} />;
  if (live.kind === "loading") return <Note>Loading…</Note>;
  return children(live.value);
}

export const styles = StyleSheet.create({
  screen: { flex: 1, backgroundColor: color.ground },
  fill: { flex: 1 },
  header: { paddingHorizontal: 20, paddingTop: 12, paddingBottom: 14, gap: 4 },
  back: { alignSelf: "flex-start", minHeight: 44, justifyContent: "center", paddingRight: 24 },
  title: { color: color.text, fontSize: 22, fontWeight: "700" },
  body: { paddingHorizontal: 16, paddingBottom: 24, gap: 12 },
  footer: { padding: 16, paddingBottom: 12, gap: 10, borderTopWidth: 1, borderTopColor: color.line },
  row: { flexDirection: "row", flexWrap: "wrap", alignItems: "center", gap: 8 },
  gap: { gap: 8 },
  panel: { padding: 14, gap: 8, borderWidth: 1, borderRadius: 14, backgroundColor: color.panel },
  pill: { paddingHorizontal: 9, paddingVertical: 3, borderRadius: 10, overflow: "hidden", fontSize: 12, fontWeight: "600" },
  text: { color: color.text, fontSize: 15, lineHeight: 22 },
  strong: { fontWeight: "600" },
  soft: { color: color.soft, fontSize: 13, lineHeight: 19 },
  mono: { color: color.soft, fontFamily: mono, fontSize: 12 },
  code: {
    padding: 14,
    borderWidth: 1,
    borderColor: color.line,
    borderRadius: 10,
    overflow: "hidden",
    backgroundColor: color.deep,
    color: color.text,
    fontFamily: mono,
    fontSize: 12,
    lineHeight: 19,
  },
  button: {
    flexGrow: 1,
    minHeight: 52,
    paddingHorizontal: 18,
    alignItems: "center",
    justifyContent: "center",
    borderWidth: 1,
    borderColor: color.edge,
    borderRadius: 12,
  },
  main: { borderColor: color.accent, backgroundColor: color.accent },
  dim: { opacity: 0.5 },
  buttonText: { color: color.text, fontSize: 15, fontWeight: "700" },
  input: {
    minHeight: 48,
    paddingHorizontal: 12,
    paddingVertical: 10,
    borderWidth: 1,
    borderColor: color.edge,
    borderRadius: 10,
    backgroundColor: color.panel,
    color: color.text,
    fontSize: 16,
  },
  multiline: { minHeight: 88, textAlignVertical: "top" },
});
