import { spawn, type ChildProcess } from "node:child_process";
import { appendFileSync, createWriteStream, mkdirSync, existsSync } from "node:fs";
import net from "node:net";
import path from "node:path";
import os from "node:os";
import { fileURLToPath } from "node:url";
import {
  nativeProcessGroup,
  reapNativeProcessGroupOnExit,
  stopNativeProcessGroup,
  type NativeProcessGroup,
} from "./native-process-group";
import {
  createNativeProcessCleanupHooks,
  startNativeSession,
  resolveNativeApplication,
  stopNativeQualificationProcesses,
} from "./native-qualification";
import { installExternalJobFixture } from "./external-job-fixture";
import { captureNativeDriverTranscript, type NativeDriverTranscript } from "./native-driver-transcript";
import { assertNativePortsAvailable, resolveNativeDriverPorts, waitForOwnedNativePorts } from "./native-driver-ports";

const here = path.dirname(fileURLToPath(import.meta.url));
// Hook-only native hold makes image-paste progress observable before the real
// clipboard read/encode/write starts, including on a fast CI filesystem.
process.env.TAURI_EXPLORER_E2E_CLIPBOARD_IMAGE_DELAY_MS ??= "2000";
const isWindows = process.platform === "win32";
const binaryName = isWindows ? "tauri-explorer.exe" : "tauri-explorer";
const application = resolveNativeApplication(
  path.resolve(here, "..", "src-tauri", "target", "debug", binaryName),
  process.env,
);

const tauriDriverBin = path.resolve(
  os.homedir(),
  ".cargo",
  "bin",
  isWindows ? "tauri-driver.exe" : "tauri-driver",
);

// On Windows, tauri-driver proxies WebDriver commands to msedgedriver.exe and
// needs an explicit path to it. GitHub windows runners preinstall it and
// export EDGEWEBDRIVER; locally, TAURI_NATIVE_DRIVER overrides.
const nativeDriver =
  process.env.TAURI_NATIVE_DRIVER ??
  (isWindows && process.env.EDGEWEBDRIVER
    ? path.join(process.env.EDGEWEBDRIVER, "msedgedriver.exe")
    : undefined);

const driverPorts = resolveNativeDriverPorts(process.env);
const driverPort = driverPorts.driver;
const backendPort = driverPorts.backend;
const tauriDriverArgs = [
  ...(nativeDriver ? ["--native-driver", nativeDriver] : []),
  "--port", String(driverPort), "--native-port", String(backendPort),
];
const driverLogPath = path.join(here, "logs", "msedgedriver.log");
// Each worker appends its own session; the file is uploaded with the WDIO logs.
const webkitDriverLogPath = path.join(here, "logs", "tauri-driver.log");

let driverProcess: ChildProcess | undefined;
let applicationProcess: ChildProcess | undefined;
let driverProcessGroup: NativeProcessGroup | undefined;
let driverTranscript: NativeDriverTranscript | undefined;

const waitForPort = async (
  port: number,
  timeoutMs: number,
): Promise<boolean> => {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const reachable = await new Promise<boolean>((resolve) => {
      const socket = net.connect(port, "127.0.0.1");
      socket.once("connect", () => {
        socket.destroy();
        resolve(true);
      });
      socket.once("error", () => resolve(false));
    });
    if (reachable) return true;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  return false;
};

const reservePort = async (): Promise<number> =>
  new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (!address || typeof address === "string") {
        server.close();
        reject(new Error("failed to allocate a WebView2 debug port"));
        return;
      }
      server.close((error) => (error ? reject(error) : resolve(address.port)));
    });
  });

const stopProcesses = async (): Promise<void> => {
  const ownedDriver = driverProcess;
  const ownedApplication = applicationProcess;
  const ownedGroup = driverProcessGroup;
  const ownedTranscript = driverTranscript;
  try {
    if (ownedGroup) {
      // WebKitWebDriver launches the application below tauri-driver. The group
      // can outlive its leader; a driver exit alone does not complete cleanup.
      await stopNativeProcessGroup(ownedGroup, "native WebKit session");
      if (driverProcessGroup === ownedGroup) driverProcessGroup = undefined;
    } else {
      await stopNativeQualificationProcesses([
        { label: "WebDriver", child: ownedDriver },
        { label: "native application", child: ownedApplication },
      ]);
    }
    // Process termination can precede stdio drain and the log's final write.
    // ADR 0021: finish evidence before declaring this session cleaned up.
    await ownedTranscript?.finish();
    if (driverTranscript === ownedTranscript) {
      driverTranscript = undefined;
    }
  } finally {
    if (
      ownedDriver &&
      (ownedDriver.exitCode !== null || ownedDriver.signalCode !== null)
    ) {
      driverProcess = undefined;
    }
    if (
      ownedApplication &&
      (ownedApplication.exitCode !== null ||
        ownedApplication.signalCode !== null)
    ) {
      applicationProcess = undefined;
    }
  }
};

// The ordinary stop runs from afterSession, which WDIO skips when session
// creation fails (for example when the application panics during setup).
reapNativeProcessGroupOnExit(() => driverProcessGroup, "native WebKit session");

const processCleanupHooks = createNativeProcessCleanupHooks({
  environment: process.env,
  stateEnvironmentKey: "TAURI_NATIVE_CLEANUP_STATE_DIRECTORY",
  stop: stopProcesses,
  // Several specs need their fixtures on the real home-directory filesystem
  // (e.g. Linux trash requires the source and its Trash directory share a
  // device; os.tmpdir() is frequently a separate tmpfs). Rooting the shared
  // cleanup directory under the home directory lets createNativeFixtureDirectory
  // serve those specs too, instead of forcing them to hand-roll their own
  // mkdtemp + immediate rmSync (#761).
  temporaryRoot: os.homedir(),
  additionalFixtureRoots: process.platform === "linux" && existsSync("/dev/shm")
    ? [{ stateEnvironmentKey: "TAURI_NATIVE_SHM_CLEANUP_STATE_DIRECTORY", temporaryRoot: "/dev/shm" }]
    : [],
});

export const config: WebdriverIO.Config = {
  runner: "local",
  specs: ["./specs/**/*.spec.ts"],
  exclude:
    process.env.VITE_E2E_NO_WARM_PRIME === "1"
      ? ["./specs/warm-window.spec.ts"]
      : [],
  maxInstances: 1,
  capabilities: [
    (isWindows
      ? {
          browserName: "webview2",
          "ms:edgeOptions": { debuggerAddress: "127.0.0.1:0" },
          "wdio:enforceWebDriverClassic": true,
        }
      : {
          // No browserName: tauri-driver fills it in for the platform's native
          // driver. WDIO defaults to WebDriver BiDi (webSocketUrl), which
          // WebKitWebDriver rejects with "Failed to match capabilities" —
          // enforce classic.
          "wdio:enforceWebDriverClassic": true,
          "tauri:options": { application },
        }) as WebdriverIO.Capabilities,
  ],
  logLevel: "info",
  bail: 0,
  // The specs were written for `$` taking the first of several matches; WDIO v10
  // throws on more than one unless told otherwise.
  strictSelectors: false,
  waitforTimeout: 15_000,
  connectionRetryTimeout: 60_000,
  connectionRetryCount: 3,
  hostname: "127.0.0.1",
  port: driverPort,
  framework: "mocha",
  reporters: ["spec"],
  mochaOpts: { ui: "bdd", timeout: 60_000, forbidOnly: !!(process.env.CI || process.env.TAURI_DND_QUALIFICATION_RUN_ID) },
  afterTest: (test, _context, outcome) => {
    // Persist runner outcomes even when native process output obscures the
    // console reporter. Separate worker files avoid concurrent append races.
    const outcomeDirectory = process.env.TAURI_NATIVE_CASE_OUTCOMES_DIRECTORY ?? path.join(here, "logs");
    mkdirSync(outcomeDirectory, { recursive: true });
    appendFileSync(path.join(outcomeDirectory, `case-outcomes-${process.pid}.jsonl`), `${JSON.stringify({
      qualificationRunId: process.env.TAURI_DND_QUALIFICATION_RUN_ID ?? null,
      sourceCommit: process.env.GITHUB_SHA ?? null, suite: test.parent, title: test.title,
      passed: outcome.passed, skipped: outcome.skipped ?? test.pending ?? false,
      duration: outcome.duration, retries: outcome.retries,
      error: outcome.error?.stack ?? outcome.error?.message ?? null,
    })}\n`);
  },
  onPrepare: () => {
    processCleanupHooks.prepare();
    installExternalJobFixture(process.env);
  },

  // WDIO skips afterSession if creation fails, so startNativeSession reaps
  // and clears the pending marker itself (a failed reap keeps it).
  beforeSession: (_config, capabilities) => startNativeSession(processCleanupHooks, async () => {
    if (!isWindows) {
      await assertNativePortsAvailable(driverPorts);
      // WebKitWebDriver inherits tauri-driver's stdio, so its own diagnostics
      // (including "page crash or hang") land here. Retain them as a run
      // artifact as well as on the console: a lost session leaves nothing else
      // to distinguish a renderer death from a driver failure (#703).
      driverProcess = spawn(tauriDriverBin, tauriDriverArgs, {
        stdio: ["ignore", "pipe", "pipe"],
        detached: process.platform === "linux",
      });
      mkdirSync(path.dirname(webkitDriverLogPath), { recursive: true });
      const driverLog = createWriteStream(webkitDriverLogPath, { flags: "a" });
      driverTranscript = captureNativeDriverTranscript(driverProcess, driverLog);
      if (process.platform === "linux") {
        driverProcessGroup = nativeProcessGroup(driverProcess);
        await waitForOwnedNativePorts(driverProcess, driverPorts);
      }
      return;
    }

    if (!nativeDriver) {
      throw new Error(
        "TAURI_NATIVE_DRIVER must point to msedgedriver.exe on Windows",
      );
    }

    const debugPort = await reservePort();
    const edgeOptions = (
      capabilities as unknown as {
        "ms:edgeOptions": Record<string, unknown>;
      }
    )["ms:edgeOptions"];
    edgeOptions.debuggerAddress = `127.0.0.1:${debugPort}`;

    applicationProcess = spawn(application, [], {
      stdio: ["ignore", process.stdout, process.stderr],
      env: {
        ...process.env,
        TAURI_E2E_WEBVIEW2_DEBUG_PORT: String(debugPort),
      },
    });
    if (!(await waitForPort(debugPort, 30_000))) {
      throw new Error(
        `WebView2 debug port ${debugPort} did not become reachable`,
      );
    }

    mkdirSync(path.dirname(driverLogPath), { recursive: true });
    driverProcess = spawn(
      nativeDriver,
      [`--port=${driverPort}`, "--verbose", `--log-path=${driverLogPath}`],
      { stdio: ["ignore", process.stdout, process.stderr] },
    );
    if (!(await waitForPort(driverPort, 10_000))) {
      throw new Error("msedgedriver did not start listening");
    }
  }),

  afterSession: processCleanupHooks.cleanup,
  onComplete: processCleanupHooks.complete,
};
