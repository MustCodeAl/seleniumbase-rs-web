// Shared DOM escaping and API error parsing utilities for Web Studio.
export function escapeHtml(str) {
    return str.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}
export async function readApiError(res) {
    const raw = await res.text();
    try {
        const parsed = JSON.parse(raw);
        if (parsed && typeof parsed.error === 'string' && parsed.error.length > 0) {
            return parsed.error;
        }
    }
    catch {
        // Fall back to plain response text when body is not JSON.
    }
    return raw || `HTTP ${res.status}`;
}
