const http = require("node:http");

const PORT = Number(process.env.PORT) || 8080;

/* Answers every request with its own path. */
class Echo {
  static count = 0;

  answer(request, response) {
    Echo.count += 1;
    const found = /^\/item\/(\d+)$/.exec(request.url);
    response.writeHead(found ? 200 : 404, { "content-type": "text/plain" });
    response.end(`${request.url}\n`);
  }
}

const echo = new Echo();
const server = http.createServer((request, response) => {
  echo.answer(request, response);
});

server.listen(PORT, () => console.log("ready", typeof server !== "undefined"));
module.exports = { server };
