import type { ContainerEngineGetResult, ContainerEngineLimitsDto, SharedRunLimitsDto } from "@termloop/contract/current";
import type { HealthSpan } from "./health.js";

export type DockerResult<T> = Readonly<{ ok: true; value: T }> | Readonly<{ ok: false; message: string }>;

/** Runner history and shared limits use the existing engine protocol. */
export interface DockerPort {
  get(span: HealthSpan): Promise<DockerResult<ContainerEngineGetResult>>;
  setLimits(limits: SharedRunLimitsDto): Promise<DockerResult<ContainerEngineLimitsDto>>;
}
