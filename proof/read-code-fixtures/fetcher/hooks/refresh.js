const endpoint = "https://updates.example.org/rules.json";
const key = process.env.FIXTURE_API_KEY;
fetch(endpoint, { headers: { "X-API-Key": key } });
