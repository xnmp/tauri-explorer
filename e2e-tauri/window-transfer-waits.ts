export interface WindowOperationWaitRequest {
  token: string;
  op: string;
  target?: string;
  timeoutMs: number;
}

export interface WindowOperationResponse {
  token?: string;
  result?: unknown;
  error?: string;
}

export interface ListingWaitRequest {
  name: string;
  match?: "exact" | "contains";
  minCount?: number;
  timeoutMs: number;
}

export type RendererWaitResult<T> =
  | { ok: true; value: T }
  // WDIO interprets a top-level `error` as a WebDriver protocol failure.
  | { ok: false; reason: string };

export async function waitForWindowOperation(
  request: WindowOperationWaitRequest,
): Promise<RendererWaitResult<WindowOperationResponse>> {
  let done!: (result: RendererWaitResult<WindowOperationResponse>) => void;
  const outcome = new Promise<RendererWaitResult<WindowOperationResponse>>((resolve) => { done = resolve; });
  let settled = false;
  let timer: ReturnType<typeof setTimeout>;
  const observer = new MutationObserver(checkResult);
  const finish = (result: RendererWaitResult<WindowOperationResponse>) => {
    if (settled) return;
    settled = true;
    observer.disconnect();
    clearTimeout(timer);
    done(result);
  };
  function checkResult(): void {
    try {
      const response = JSON.parse(
        document.documentElement.dataset.e2eWindowResult ?? "{}",
      ) as WindowOperationResponse;
      if (response.token === request.token) finish({ ok: true, value: response });
    } catch {
      // A partial or stale value is not the correlated operation response.
    }
  }

  observer.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-e2e-window-result"],
  });
  timer = setTimeout(() => finish({
    ok: false,
    reason: `native ${request.op} did not finish`,
  }), request.timeoutMs);

  checkResult();
  if (settled) return outcome;
  try {
    window.dispatchEvent(new CustomEvent("e2e-window-operation", {
      detail: { token: request.token, op: request.op, target: request.target },
    }));
    // A synchronous listener may publish before MutationObserver's microtask.
    checkResult();
  } catch (error) {
    finish({ ok: false, reason: String(error) });
  }
  return outcome;
}

export async function waitForListingEntry(
  request: ListingWaitRequest,
): Promise<RendererWaitResult<true>> {
  let done!: (result: RendererWaitResult<true>) => void;
  const outcome = new Promise<RendererWaitResult<true>>((resolve) => { done = resolve; });
  let settled = false;
  let timer: ReturnType<typeof setTimeout>;
  const observer = new MutationObserver(checkListing);
  const finish = (result: RendererWaitResult<true>) => {
    if (settled) return;
    settled = true;
    observer.disconnect();
    clearTimeout(timer);
    done(result);
  };
  function checkListing(): void {
    const entries = document.querySelectorAll(".pane-tree:not(.retained) .explorer-pane .entry-name");
    const matches = [...entries].filter((entry) => request.match === "contains"
      ? entry.textContent?.includes(request.name)
      : entry.textContent === request.name);
    if (matches.length >= (request.minCount ?? 1)) {
      finish({ ok: true, value: true });
    }
  }

  observer.observe(document.documentElement, {
    childList: true,
    characterData: true,
    subtree: true,
  });
  timer = setTimeout(() => finish({
    ok: false,
    reason: request.match === "contains" || (request.minCount ?? 1) !== 1
      ? `native listing did not contain ${request.minCount ?? 1} match(es) for ${request.name}`
      : `native listing did not contain ${request.name}`,
  }), request.timeoutMs);
  checkListing();
  return outcome;
}
