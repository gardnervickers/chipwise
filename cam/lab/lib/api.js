// Event logging for the Lab when it is served by Chipwise.
const base = new URL(document.querySelector('meta[name="chipwise-api"]')?.content || location.origin);

class ApiError extends Error {
  constructor(message, status = 0, details) {
    super(message);
    this.status = status;
    this.details = details;
  }
}

export const api = {
  async labEventLog() {
    let response;
    try {
      response = await fetch(new URL('/api/event-log', base).href, {cache:'no-store'});
    } catch (error) {
      if (error.name === 'AbortError') throw error;
      throw new ApiError(`Server not reachable at ${base.host}`);
    }
    if (!response.ok) {
      const text = await response.text();
      let message = text;
      let details;
      try {
        const payload = JSON.parse(text);
        message = payload.message || payload.error?.message || payload.error || text;
        details = payload.details;
      } catch { /* Keep a plain-text server error. */ }
      throw new ApiError(message || response.statusText, response.status, details);
    }
    if (response.status === 204) return undefined;
    if (response.status === 202) {
      const text = await response.text();
      return text ? JSON.parse(text) : undefined;
    }
    return response.json();
  },

  recordLabEvents(session, events) {
    const url = new URL('/api/lab/events/' + encodeURIComponent(session), base);
    return fetch(url.href, {
      method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(events),keepalive:true,
    });
  },
};
