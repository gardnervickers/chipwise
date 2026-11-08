// CONTRACT MOCK of the Tool library and Machines screens (tool-library-manager.js and
// machine-profile-manager.js), for host tests only. It renders nothing real: it records what the
// host mounted it with, so a test can act as the screen would through the agreed API, the store
// and onContextChange. It is not the components' code and proves nothing about them.
//
// requestClose(proceed) is the screens' agreed close question: with nothing unsaved (`unsaved`
// false, the default) it calls `proceed` at once and returns true; otherwise it returns false and
// keeps only the latest `proceed`, which the test answers as the user would: keepEditing() forgets
// it, discard() calls it.
//
// `realScreens`, when a test sets it, mounts the REAL component for a kind instead (in a DOM of
// the test's own): mount(kind, options) -> handle. The entry is still recorded, and destroy goes
// to the real handle.
export const mounts = [];
export const realScreens = { mount: null };

function mount(kind, container, options) {
  const entry = { kind, container, options, contexts: [structuredClone(options.context)], destroyed: false, unsaved: false, asking: null, real: null };
  container.innerHTML = `<div class="contract-mock" data-mock="${kind}">contract mock: ${kind}</div>`;
  mounts.push(entry);
  if (realScreens.mount) {
    entry.real = realScreens.mount(kind, options);
    const handle = { requestClose: (proceed) => entry.real.requestClose(proceed), destroy() { entry.destroyed = true; entry.real.destroy(); } };
    if (entry.real.updateContext) handle.updateContext = (context) => { entry.contexts.push(structuredClone(context)); entry.real.updateContext(context); };
    return handle;
  }
  entry.keepEditing = () => { entry.asking = null; };
  entry.discard = () => { const proceed = entry.asking; entry.asking = null; proceed?.(); };
  const handle = {
    requestClose(proceed) {
      if (entry.destroyed) return false;
      if (!entry.unsaved) { entry.asking = null; proceed(); return true; }
      entry.asking = proceed;
      return false;
    },
    destroy() { entry.destroyed = true; entry.asking = null; },
  };
  // The machine screen takes context updates; the tool library's API has none.
  if (kind === "machine") handle.updateContext = (context) => { entry.contexts.push(structuredClone(context)); };
  return handle;
}

export function mountToolLibraryManager(container, options) { return mount("tools", container, options); }
export function mountMachineProfileManager(container, options) { return mount("machine", container, options); }
