import type { Dashboard, Goal, Report, Simulation, Transaction } from './types';

export async function request<T>(endpoint: string, init?: RequestInit): Promise<T> {
  let response: Response;
  try {
    response = await fetch(`/api${endpoint}`, { ...init, headers: { 'Content-Type': 'application/json', ...init?.headers } });
  } catch {
    throw new Error('Cannot reach the local API. Is the Python backend running on 127.0.0.1:8000?');
  }
  let data: unknown;
  try { data = await response.json(); } catch { data = null; }
  if (!response.ok) {
    const detail = data && typeof data === 'object' && 'detail' in data ? String(data.detail) : `Request failed (${response.status})`;
    throw new Error(detail);
  }
  return data as T;
}
export const api = {
  dashboard: () => request<Dashboard>('/dashboard'),
  transactions: () => request<Transaction[]>('/transactions'),
  reports: () => request<Report>('/reports'),
  simulator: (price: number, saved: number, monthly?: number) => request<Simulation>(`/simulator?price=${Math.max(1, Math.round(price))}&saved=${Math.max(0, Math.round(saved))}${monthly === undefined ? '' : `&monthly=${Math.round(monthly)}`}`),
  correctCategory: (id: number, category: string, remember_merchant: boolean) => request<{ ok: boolean }>(`/transactions/${id}/category`, { method: 'PATCH', body: JSON.stringify({ category, remember_merchant }) }),
  createGoal: (name: string, target: number) => request<Goal>('/goals', { method: 'POST', body: JSON.stringify({ name, target }) }),
  allocate: (id: number, amount: number) => request<{ ok: boolean }>(`/goals/${id}/allocate`, { method: 'POST', body: JSON.stringify({ amount }) }),
  reconcile: (balance: number) => request<{ bank_balance: number }>('/balance/reconcile', { method: 'POST', body: JSON.stringify({ balance }) }),
};
