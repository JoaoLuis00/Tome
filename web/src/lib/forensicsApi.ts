import { del, patch, post, put, request, withQuery } from './api';
import type {
  AssetCatalystRiskResponse,
  AssetForensicsResponse,
  BinaryRiskSettings,
  BiologicalShockRequest,
  BiologicalShockResult,
  CalibrationScorecardResponse,
  CatalystRubricResponse,
  ConvictionTreeResponse,
  CreateControlBenchmarkPayload,
  CrossExamineTrialsPayload,
  CuratedControlBenchmark,
  GeneticDirectionality,
  HypothesisWhatIfPayload,
  HypothesisWhatIfResponse,
  LiteratureMethodsHintsResponse,
  PortfolioMoaExposure,
  ProgramCmcChecklist,
  ProgramMoaAttributes,
  ProgramPkPdProfile,
  ProtocolCrossExamResult,
  ReadThroughEventKind,
  ReadThroughSimResponse,
  SaveCatalystRubricPayload,
  SaveProgramCmcChecklistPayload,
  SaveProgramMoaAttributesPayload,
  SaveProgramPkPdPayload,
  TargetRadarResponse,
  TradeMoaOverlapCheck,
  TradeMoaOverlapRequest,
  TrialCrossExamsResponse,
  TrialSafetyForensicsResponse,
  UpdateDirectionalityResponse,
} from './forensicsTypes';

export const forensicsApi = {
  getAssetCatalystRisk: (assetId: string) =>
    request<AssetCatalystRiskResponse>(
      `/api/assets/${encodeURIComponent(assetId)}/catalyst-risk`,
    ),

  getBinaryRiskSettings: () => request<BinaryRiskSettings>('/api/settings/binary-risk'),

  updateBinaryRiskSettings: (payload: BinaryRiskSettings) =>
    put<BinaryRiskSettings>('/api/settings/binary-risk', payload),

  getPortfolioMoaExposure: (portfolioId: string) =>
    request<PortfolioMoaExposure>(
      `/api/portfolios/${encodeURIComponent(portfolioId)}/moa-exposure`,
    ),

  runMoaStressTest: (portfolioId: string, payload: BiologicalShockRequest) =>
    post<BiologicalShockResult>(
      `/api/portfolios/${encodeURIComponent(portfolioId)}/moa-stress-test`,
      payload,
    ),

  checkTradeMoaOverlap: (portfolioId: string, payload: TradeMoaOverlapRequest) =>
    post<TradeMoaOverlapCheck>(
      `/api/portfolios/${encodeURIComponent(portfolioId)}/trade-moa-check`,
      payload,
    ),

  getAssetForensics: (assetId: string) =>
    request<AssetForensicsResponse>(`/api/assets/${encodeURIComponent(assetId)}/forensics`),

  getCatalystRubric: (catalystId: string) =>
    request<CatalystRubricResponse>(`/api/catalysts/${encodeURIComponent(catalystId)}/rubric`),

  createCatalystRubric: (catalystId: string, payload: SaveCatalystRubricPayload) =>
    post<CatalystRubricResponse>(
      `/api/catalysts/${encodeURIComponent(catalystId)}/rubric`,
      payload,
    ),

  updateCatalystRubric: (catalystId: string, payload: SaveCatalystRubricPayload) =>
    patch<CatalystRubricResponse>(
      `/api/catalysts/${encodeURIComponent(catalystId)}/rubric`,
      payload,
    ),

  // Phase 8B — MoA Radar, Protocol Cross-Exam, Safety Forensics & Control Benchmarks
  getTargetRadar: (opts?: { ta?: string; refresh_crowding?: boolean }) =>
    request<TargetRadarResponse>(
      withQuery('/api/targets/radar', {
        ta: opts?.ta?.trim(),
        refresh_crowding: opts?.refresh_crowding || undefined,
      }),
    ),

  updateTargetDirectionality: (
    targetId: string,
    directionality_verified: GeneticDirectionality | null,
  ) =>
    patch<UpdateDirectionalityResponse>(
      `/api/targets/${encodeURIComponent(targetId)}/directionality`,
      { directionality_verified },
    ),

  crossExamineTrials: (payload: CrossExamineTrialsPayload) =>
    post<ProtocolCrossExamResult>('/api/trials/cross-examine', payload),

  getTrialCrossExams: (trialId: string) =>
    request<TrialCrossExamsResponse>(
      `/api/trials/${encodeURIComponent(trialId)}/cross-exams`,
    ),

  getTrialSafetyForensics: (trialId: string) =>
    request<TrialSafetyForensicsResponse>(
      `/api/trials/${encodeURIComponent(trialId)}/safety-forensics`,
    ),

  listProgramControlBenchmarks: (programId: string) =>
    request<CuratedControlBenchmark[]>(
      `/api/programs/${encodeURIComponent(programId)}/control-benchmarks`,
    ),

  createProgramControlBenchmark: (
    programId: string,
    payload: CreateControlBenchmarkPayload,
  ) =>
    post<CuratedControlBenchmark>(
      `/api/programs/${encodeURIComponent(programId)}/control-benchmarks`,
      payload,
    ),

  deleteProgramControlBenchmark: (programId: string, benchmarkId: string) =>
    del(`/api/programs/${encodeURIComponent(programId)}/control-benchmarks/${encodeURIComponent(benchmarkId)}`),

  // Phase 8C — Signed Class Read-Through, 4-Factor Conviction, PK/PD, CMC & OA Methods
  getProgramMoaAttributes: (programId: string) =>
    request<ProgramMoaAttributes>(
      `/api/programs/${encodeURIComponent(programId)}/moa-attributes`,
    ),

  saveProgramMoaAttributes: (programId: string, payload: SaveProgramMoaAttributesPayload) =>
    post<ProgramMoaAttributes>(
      `/api/programs/${encodeURIComponent(programId)}/moa-attributes`,
      payload,
    ),

  getProgramReadThroughSim: (programId: string, eventKind?: ReadThroughEventKind) =>
    request<ReadThroughSimResponse>(
      withQuery(`/api/programs/${encodeURIComponent(programId)}/read-through-sim`, {
        event_kind: eventKind,
      }),
    ),

  getProgramConvictionTree: (programId: string) =>
    request<ConvictionTreeResponse>(
      `/api/programs/${encodeURIComponent(programId)}/conviction-tree`,
    ),

  runHypothesisWhatIf: (hypothesisId: string, payload: HypothesisWhatIfPayload) =>
    post<HypothesisWhatIfResponse>(
      `/api/hypotheses/${encodeURIComponent(hypothesisId)}/what-if`,
      payload,
    ),

  getCalibrationScorecard: () =>
    request<CalibrationScorecardResponse>('/api/research/calibration-scorecard'),

  getProgramPkPd: (programId: string) =>
    request<ProgramPkPdProfile>(`/api/programs/${encodeURIComponent(programId)}/pk-pd`),

  saveProgramPkPd: (programId: string, payload: SaveProgramPkPdPayload) =>
    put<ProgramPkPdProfile>(`/api/programs/${encodeURIComponent(programId)}/pk-pd`, payload),

  getProgramCmcChecklist: (programId: string) =>
    request<ProgramCmcChecklist>(
      `/api/programs/${encodeURIComponent(programId)}/cmc-checklist`,
    ),

  saveProgramCmcChecklist: (programId: string, payload: SaveProgramCmcChecklistPayload) =>
    put<ProgramCmcChecklist>(
      `/api/programs/${encodeURIComponent(programId)}/cmc-checklist`,
      payload,
    ),

  getLiteratureMethodsHints: (paperId: string) =>
    request<LiteratureMethodsHintsResponse>(
      `/api/literature/${encodeURIComponent(paperId)}/methods-hints`,
    ),
};
