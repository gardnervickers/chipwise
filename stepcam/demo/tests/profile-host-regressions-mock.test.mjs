// The accepted export-state and open-intent regressions, run against the CONTRACT MOCKS of the
// profile store and screens (profile-host-store-mock.mjs, profile-host-components-mock.mjs).
// Running those two files directly uses the real modules beside app.js instead.
process.env.STEPCAM_PROFILE_MODULES = "mock";
await import("./export-state.test.mjs");
await import("./open-intent.test.mjs");
