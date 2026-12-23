window.TimetableAPI = (() => {
  const defaultBase = window.TIMETABLING_API_URL || localStorage.getItem('timetabling_api_url') || 'http://localhost:8000';
  async function request(path, options = {}) {
    if (!defaultBase) throw new Error('API URL не задан');
    const response = await fetch(`${defaultBase}${path}`, { ...options, headers: { ...(options.body instanceof FormData ? {} : {'Content-Type':'application/json'}), ...(options.headers || {}) } });
    if (!response.ok) throw new Error(`Backend: ${response.status}`);
    return response.status === 204 ? null : response.json();
  }
  return {
    isConfigured: () => Boolean(defaultBase),
    setBaseUrl: url => localStorage.setItem('timetabling_api_url', url),
    importFiles: files => { const body = new FormData(); files.forEach(file => body.append('files', file)); return request('/api/import', {method:'POST', body}); },
    importResult: importId => request(`/api/import/${encodeURIComponent(importId)}`),
    groups: () => request('/api/groups'),
    importedData: type => request(`/api/imported-data/${encodeURIComponent(type)}`),
    readiness: (group, week) => request(`/api/readiness?group=${encodeURIComponent(group)}&week=${encodeURIComponent(week)}`),
    generate: payload => request('/api/schedules/generate', {method:'POST', body:JSON.stringify(payload)}),
    moveLesson: payload => request('/api/schedules/move', {method:'POST', body:JSON.stringify(payload)}),
    save: payload => request('/api/schedules', {method:'POST', body:JSON.stringify(payload)}),
    load: (group, week) => request(`/api/schedules?group=${encodeURIComponent(group)}&week=${encodeURIComponent(week)}`),
    versions: (group, week) => request(`/api/schedules/versions?group=${encodeURIComponent(group)}&week=${encodeURIComponent(week)}`),
    restoreVersion: versionId => request(`/api/schedules/versions/${encodeURIComponent(versionId)}/restore`, {method:'POST'}),
    exportCsv: payload => request('/api/schedules/export/csv', {method:'POST', body:JSON.stringify(payload)})
  };
})();
