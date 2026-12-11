# Reviewed Windows GPU picker contracts

These amendments follow ADR-0093 and cover the Windows x64 picker. They
were accepted and implemented with the 0.7.5 release candidate; this file
is kept as the review record. A cross-platform extension is a separate plan.
Existing provider choices, assets, settings, model variants and index
formats remain compatible.

## SPEC-0012

- **R44 amendment.** Automatic retains the existing platform backend and
  power preference. The Windows adapter-aware pack publishes
  `SeekyD3D12AdapterLuid=2` on supported ORT EP devices. Explicit selection
  attaches the ORT device matched by current LUID and enables
  `seekyUseEpAdapter`. The plugin requests that LUID from the D3D12 backend
  and verifies the actual native device. Missing capability, stale or
  ambiguous identity, failed verification, or runtime failure refuses
  WebGPU for the requested role. The existing CPU fallback applies and the
  engine never substitutes another physical GPU for the explicit choice.
  Existing parity, precision, power and workload rules still apply.
- **R62 amendment.** Explicit named WebGPU roles may include the selected
  adapter once a session has verified it. A benchmark may name it only
  when it records a WebGPU measurement with that verified session. Keep
  raw LUIDs, hardware PnP keys and private adapter hashes out of public
  diagnostics, the configuration snapshot, and the shell payloads.
- **R63 amendment.** For a manual choice, apply measurements and parity
  only when both the private persistent adapter identity and driver
  match. Existing automatic measurements remain readable. Manual
  selection does not consume automatic or other-adapter calibration.
  A missing driver version permits only process-local calibration.
  A saved pending choice does not change active cache scope until the
  next process starts.

## SPEC-0014

- **R104 amendment.** Show the verified physical adapter name for a role
  serving a manual WebGPU choice. Roles that fell back show CPU.
- **Accepted new Settings requirement.** Show **GPU device** in
  Preferences next to the acceleration policy when the installed
  WebGPU pack offers at least two eligible named devices. Include
  Automatic and each selectable name. Preserve a way to clear a saved but
  unavailable choice. Saving the preference takes effect at the next
  process launch. Show a restart notice and the active device when
  available while a change is pending. Supply en and pt strings in
  both themes. Selecting a GPU does not enable acceleration or start
  a speed test by itself.

## Accepted IPC and settings

- Persist `providers.webgpu_adapter` only for an explicit choice. Store
  the engine's private hash of the Windows `D3DKMT_PNP_KEY_HARDWARE`
  value. Reject unresolved, linked, or duplicated device identities.
  Resolve the stored identity at launch, with no enumeration ordinals
  persisted. Existing settings without the key select Automatic.
- Add read and write commands for the picker. The read response includes
  a names-and-tokens list, a saved token when it is still available, an
  active name if verified, an unavailable-choice flag, and a restart
  flag. The engine keeps a current token-to-identity map privately.
  Tokens are opaque and regenerated for each desktop process, and the
  engine revalidates the current token and pack capability on write.
  A null choice clears the saved preference. Stale tokens produce a
  typed invalid-choice result. Persist atomically before acknowledging
  a write.
- Save-only IPC does not unload sessions. The next fresh process
  snapshots the setting before constructing any inference session or
  calibration. When the selected device fails, report the refusal under
  the existing workload and component scopes.

## Verification

- `provider_settings_legacy_file_defaults_to_automatic_gpu`
- `gpu_preference_resolves_after_inventory_reorder`
- `unavailable_explicit_gpu_uses_cpu_without_trying_another_adapter`
- `adapter_calibration_does_not_cross_gpu_or_driver`
- `gpu_picker_ipc_and_diagnostics_omit_private_adapter_identity`
- `legacy_webgpu_pack_offers_only_automatic_selection`
- `gpu_picker_lists_detected_names_and_saves_a_pending_choice`
- `gpu_picker_can_reset_a_missing_preference`
- `gpu_picker_rejects_a_stale_choice_token`

Run the full green suite. Test each GPU, driver change and unavailable
choice on the Windows development pack before publishing. Record R46
qualification separately on the reference discrete GPU.
