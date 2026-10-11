/**
 * Shared test doubles for the recovery lane (#94): call shapes for recovery
 * API fakes, matching byron_studio::journal's serde structs exactly.
 */
export interface RecoveryCall {
  cmd: string;
  args: Record<string, unknown>;
}
