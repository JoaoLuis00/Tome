import { request } from './api';
import type {
  AssetCatalystRiskResponse,
  AssetForensicsResponse,
  BinaryRiskSettings,
  BiologicalShockRequest,
  BiologicalShockResult,
  CatalystRubricResponse,
  PortfolioMoaExposure,
  SaveCatalystRubricPayload,
  TradeMoaOverlapCheck,
  TradeMoaOverlapRequest,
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
};
