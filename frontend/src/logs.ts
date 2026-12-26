/** 只标记原文中的字段边界。所有内容均以文本节点输出，复制时保留原始日志。 */
export interface LogPart {
  text: string;
  tone?: string;
}

/** Nginx 默认转义引号及控制字符，带引号的字段可直接按边界拆分。 */
const access =
  /^(\S+)( - \S+ )(\[[^\]]+\]) ("[^"]*") (\d{3}) (\d+) ("[^"]*") ("[^"]*")(.*)$/;
const diagnostic = /^(\d{4}\/\d{2}\/\d{2} \d\d:\d\d:\d\d) (\[\w+\])(.*)$/;
const methods = new Map([
  ["GET", "success"],
  ["POST", "info"],
  ["PUT", "warning"],
  ["PATCH", "warning"],
  ["DELETE", "danger"],
]);

/** 保留请求行的引号、空格与协议版本，非标准请求直接显示。 */
function requestParts(request: string): LogPart[] {
  const match = /^"([A-Z]+) (\S+)( HTTP\/[^"]+)?"$/.exec(request);
  if (!match) return [{ text: request }];
  return [
    { text: '"' },
    { text: match[1]!, tone: methods.get(match[1]!) },
    { text: " " },
    { text: match[2]!, tone: "warning" },
    { text: (match[3] ?? "") + '"' },
  ];
}

/** 无法识别的行完整保留，不解析 JSON 或改写时区。 */
export function logParts(line: string): LogPart[] {
  const error = diagnostic.exec(line);
  if (error) {
    const level = error[2]!;
    return [
      { text: error[1]!, tone: "muted" },
      { text: " " },
      {
        text: level,
        tone:
          level === "[warn]"
            ? "warning"
            : /error|crit|alert|emerg/.test(level)
              ? "danger"
              : "info",
      },
      { text: error[3]! },
    ];
  }
  const match = access.exec(line);
  if (!match) return [{ text: line }];
  const status = match[5]!;
  return [
    { text: match[1]!, tone: "info" },
    { text: match[2]! },
    { text: match[3]!, tone: "muted" },
    { text: " " },
    ...requestParts(match[4]!),
    { text: " " },
    {
      text: status,
      tone: ["", "info", "success", "warning", "danger", "critical"][
        Number(status[0])
      ],
    },
    { text: " " + match[6] + " " + match[7] + " " },
    { text: match[8]!, tone: "muted" },
    { text: match[9]! },
  ];
}
