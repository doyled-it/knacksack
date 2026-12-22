require "yaml"

path = File.expand_path("../docs/registry-mirror/.github/workflows/mirror.yml", __dir__)
workflow = YAML.safe_load(File.read(path))
triggers = workflow.fetch("on")
raise "expected scheduled and manual runs" unless triggers == {
  "schedule" => [{ "cron" => "*/30 * * * *" }],
  "workflow_dispatch" => nil
}
raise "unexpected permissions" unless workflow.fetch("permissions") == { "contents" => "write" }
raise "runs must be serialized" unless workflow.fetch("concurrency").fetch("cancel-in-progress") == false
raise "expected a full placeholder commit" unless workflow.fetch("env").fetch("KNACKSACK_REF") == "0" * 40
job, *others = workflow.fetch("jobs").values
raise "expected one mirror job" unless job && others.empty?
steps = job.fetch("steps")
checkouts = steps.map { |step| step["uses"] }.compact
unless checkouts.size == 2 && checkouts.all? { |use| use.match?(/\Aactions\/checkout@[a-f0-9]{40}\z/) }
  raise "mirror and source checkouts must pin the action by commit"
end
runs = steps.map { |step| step["run"] }.compact
raise "use environment variables in shell steps" if runs.any? { |run| run.include?('${{') }
raise "expected the shared mirror checker" unless runs.any? { |run| run.include?("scripts/registry/mirror-check.sh") }
puts "Verified mirror workflow YAML, permissions, schedule, checkouts and shell inputs"
