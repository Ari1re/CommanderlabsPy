// Forge (core/src/forge.rs): the rules engine behind Play and deck tests.
// ensureForge() installs whatever's missing (Java, Forge) before a game.

import { api, runJob, type Job } from './api';

export interface ForgeStatus {
  ready: boolean;
  jar: string | null;
  java: string | null;
  java_version: number | null;
  user_dir: string;
  message: string;
  download_url: string;
  java_url: string;
}

/** Forge update check (forge::update_info). */
export interface ForgeUpdate {
  installed: string | null;
  /** The release Commander Lab's table is built for (what an update installs). */
  supported: string;
  /** Forge's newest release, if GitHub answered. */
  latest: string | null;
  update_available: boolean;
  newer_upstream: boolean;
  ahead: boolean;
  managed: boolean;
}

/** Forge's status, installing Forge and/or Java first if they're missing. */
export async function ensureForge(onJob: (job: Job) => void): Promise<ForgeStatus> {
  const status = await api<ForgeStatus>('forge_status');
  if (status.ready) return status;
  const after = await runJob<ForgeStatus>('forge_install', {}, onJob, 700);
  if (!after.ready) throw new Error(after.message);
  return after;
}

/** Replace an older Forge with the release the table is built for. */
export async function updateForge(onJob: (job: Job) => void): Promise<ForgeStatus> {
  const after = await runJob<ForgeStatus>('forge_install', { update: true }, onJob, 700);
  if (!after.ready) throw new Error(after.message);
  return after;
}

/** Is there a Forge update? null on phones or when the check fails. */
export async function checkForgeUpdate(): Promise<ForgeUpdate | null> {
  try {
    return await api<ForgeUpdate | null>('forge_update_check');
  } catch {
    return null;
  }
}
