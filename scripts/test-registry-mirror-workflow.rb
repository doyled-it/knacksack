require "yaml"
require "open3"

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

source_index = steps.index { |step| step.dig("with", "repository") == "doyled-it/knacksack" }
source = source_index && steps.fetch(source_index).fetch("with")
unless source && source["ref"] == '${{ env.KNACKSACK_REF }}' && source["persist-credentials"] == false
  raise "expected the verifier checkout to use the declared commit with credentials disabled"
end
build_index = steps.index { |step| step["run"] == "cargo build -p registry-tools --locked --release" }
mirror_index = steps.index { |step| step.dig("with", "path") == "mirror" }
unless build_index && mirror_index && 0 < source_index && source_index < build_index && build_index < mirror_index
  raise "validate the pin first, then build the verifier before the writable mirror checkout"
end
validation = steps.first.fetch("run")
{
  "main" => false,
  "0" * 40 => false,
  "a" * 39 => false,
  "z" * 40 => false,
  "abc012DEF3" * 4 => true
}.each do |ref, allowed|
  output, status = Open3.capture2e({ "KNACKSACK_REF" => ref }, "bash", "-e", "-c", validation)
  unless status.success? == allowed && (allowed || output.include?("KNACKSACK_REF"))
    raise "unexpected pin validation for #{ref.inspect}: #{output}"
  end
end
record = runs.find { |run| run.include?("scripts/registry/mirror-check.sh") }
unless record && record.lines.last.strip == 'exit "$status"' &&
       record.index('git push') && record.index('git push') < record.index('exit "$status"')
  raise "expected the mirror step to push verified warnings before returning their exit code"
end
puts "Verified mirror workflow YAML, pins, credential isolation and warning exit status"
