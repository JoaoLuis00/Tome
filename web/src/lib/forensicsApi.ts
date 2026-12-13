import { request } from './api';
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
    request<BinaryRiskSettings>('/api/settings/binary-risk', {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  getPortfolioMoaExposure: (portfolioId: string) =>
    request<PortfolioMoaExposure>(
      `/api/portfolios/${encodeURIComponent(portfolioId)}/moa-exposure`,
    ),

  runMoaStressTest: (portfolioId: string, payload: BiologicalShockRequest) =>
    request<BiologicalShockResult>(
      `/api/portfolios/${encodeURIComponent(portfolioId)}/moa-stress-test`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),

  checkTradeMoaOverlap: (portfolioId: string, payload: TradeMoaOverlapRequest) =>
    request<TradeMoaOverlapCheck>(
      `/api/portfolios/${encodeURIComponent(portfolioId)}/trade-moa-check`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),

  getAssetForensics: (assetId: string) =>
    request<AssetForensicsResponse>(`/api/assets/${encodeURIComponent(assetId)}/forensics`),

  getCatalystRubric: (catalystId: string) =>
    request<CatalystRubricResponse>(`/api/catalysts/${encodeURIComponent(catalystId)}/rubric`),

  createCatalystRubric: (catalystId: string, payload: SaveCatalystRubricPayload) =>
    request<CatalystRubricResponse>(`/api/catalysts/${encodeURIComponent(catalystId)}/rubric`, {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

  updateCatalystRubric: (catalystId: string, payload: SaveCatalystRubricPayload) =>
    request<CatalystRubricResponse>(`/api/catalysts/${encodeURIComponent(catalystId)}/rubric`, {
      method: 'PATCH',
      body: JSON.stringify(payload),
    }),

  // Phase 8B — MoA Radar, Protocol Cross-Exam, Safety Forensics & Control Benchmarks
  getTargetRadar: (opts?: { ta?: string; refresh_crowding?: boolean }) => {
    const params = new URLSearchParams();
    if (opts?.ta?.trim()) params.set('ta', opts.ta.trim());
    if (opts?.refresh_crowding) params.set('refresh_crowding', 'true');
    const qs = params.toString();
    return request<TargetRadarResponse>(`/api/targets/radar${qs ? `?${qs}` : ''}`);
  },

  updateTargetDirectionality: (
    targetId: string,
    directionality_verified: GeneticDirectionality | null,
  ) =>
    request<UpdateDirectionalityResponse>(
      `/api/targets/${encodeURIComponent(targetId)}/directionality`,
      {
        method: 'PATCH',
        body: JSON.stringify({ directionality_verified }),
      },
    ),

  crossExamineTrials: (payload: CrossExamineTrialsPayload) =>
    request<ProtocolCrossExamResult>('/api/trials/cross-examine', {
      method: 'POST',
      body: JSON.stringify(payload),
    }),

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
    request<CuratedControlBenchmark>(
      `/api/programs/${encodeURIComponent(programId)}/control-benchmarks`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),

  deleteProgramControlBenchmark: (programId: string, benchmarkId: string) =>
    request<void>(
      `/api/programs/${encodeURIComponent(programId)}/control-benchmarks/${encodeURIComponent(benchmarkId)}`,
      {
        method: 'DELETE',
      },
    ),

  // Phase 8C — Signed Class Read-Through, 4-Factor Conviction, PK/PD, CMC & OA Methods
  getProgramMoaAttributes: (programId: string) =>
    request<ProgramMoaAttributes>(
      `/api/programs/${encodeURIComponent(programId)}/moa-attributes`,
    ),

  saveProgramMoaAttributes: (programId: string, payload: SaveProgramMoaAttributesPayload) =>
    request<ProgramMoaAttributes>(
      `/api/programs/${encodeURIComponent(programId)}/moa-attributes`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),

  getProgramReadThroughSim: (programId: string, eventKind?: ReadThroughEventKind) => {
    const qs = eventKind ? `?event_kind=${encodeURIComponent(eventKind)}` : '';
    return request<ReadThroughSimResponse>(
      `/api/programs/${encodeURIComponent(programId)}/read-through-sim${qs}`,
    );
  },

  getProgramConvictionTree: (programId: string) =>
    request<ConvictionTreeResponse>(
      `/api/programs/${encodeURIComponent(programId)}/conviction-tree`,
    ),

  runHypothesisWhatIf: (hypothesisId: string, payload: HypothesisWhatIfPayload) =>
    request<HypothesisWhatIfResponse>(
      `/api/hypotheses/${encodeURIComponent(hypothesisId)}/what-if`,
      {
        method: 'POST',
        body: JSON.stringify(payload),
      },
    ),

  getCalibrationScorecard: () =>
    request<CalibrationScorecardResponse>('/api/research/calibration-scorecard'),

  getProgramPkPd: (programId: string) =>
    request<ProgramPkPdProfile>(`/api/programs/${encodeURIComponent(programId)}/pk-pd`),

  saveProgramPkPd: (programId: string, payload: SaveProgramPkPdPayload) =>
    request<ProgramPkPdProfile>(`/api/programs/${encodeURIComponent(programId)}/pk-pd`, {
      method: 'PUT',
      body: JSON.stringify(payload),
    }),

  getProgramCmcChecklist: (programId: string) =>
    request<ProgramCmcChecklist>(
      `/api/programs/${encodeURIComponent(programId)}/cmc-checklist`,
    ),

  saveProgramCmcChecklist: (programId: string, payload: SaveProgramCmcChecklistPayload) =>
    request<ProgramCmcChecklist>(
      `/api/programs/${encodeURIComponent(programId)}/cmc-checklist`,
      {
        method: 'PUT',
        body: JSON.stringify(payload),
      },
    ),

  getLiteratureMethodsHints: (paperId: string) =>
    request<LiteratureMethodsHintsResponse>(
      `/api/literature/${encodeURIComponent(paperId)}/methods-hints`,
    ),
};
