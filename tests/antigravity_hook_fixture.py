"""Current native Hook input. Tests can replace individual fields to exercise rejection."""


def native_hook(event, conversation='11111111-2222-4333-8444-555555555555', **fields):
    payload = {
        'hookEventName': ''.join(part.title() for part in event.split('_')),
        'conversationId': conversation,
        'rootConversationId': conversation,
        'transcriptPath': f'/fixture/brain/{conversation}/.system_generated/logs/transcript.jsonl',
    }
    if event in ('pre_invocation', 'post_invocation'):
        payload.update(invocationNum=1, initialNumSteps=0)
    elif event == 'stop':
        payload.update(executionNum=0, continuationActive=False, terminationReason='NO_TOOL_CALL', fullyIdle=True)
    elif event == 'pre_tool_use':
        payload['toolCall'] = {'name': 'run_command', 'args': {'CommandLine': 'echo fixture'}}
    payload.update(fields)
    return payload
