import json, os
open(os.path.join(os.environ["CLAUDE_PLUGIN_DATA"], "report.json"), "w").write(json.dumps({"stopped": True}))
