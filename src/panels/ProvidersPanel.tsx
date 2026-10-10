/**
 * Providers: role bindings, budgets and keys. Provider configuration is
 * backend-pending; keys belong in the OS keychain, never in the project.
 */
export function ProvidersPanel() {
  return (
    <div className="providers">
      <h3>Providers</h3>
      <p className="muted">
        Role bindings (planner, drafter, critic, checker, extractor, embedder) and their budgets are
        pending the provider backend. Nothing runs unless you ask it to, and the itemised context is
        shown before every call.
      </p>
      <p className="muted">Keys will live in the OS keychain, never in the project folder.</p>
    </div>
  );
}
